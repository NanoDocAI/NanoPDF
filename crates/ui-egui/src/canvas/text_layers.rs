use super::{Arc, HashMap, PageText};

/// Native extraction alone supplies find, selection, markup and clipboard text.
#[derive(Default)]
pub(crate) struct TextLayers {
    revision: u64,
    native: HashMap<usize, Arc<PageText>>,
}

impl TextLayers {
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub(crate) fn get(&self, page: &usize) -> Option<&Arc<PageText>> {
        self.native.get(page)
    }

    pub(crate) fn contains_key(&self, page: &usize) -> bool {
        self.get(page).is_some()
    }

    pub(crate) fn insert(&mut self, page: usize, text: Arc<PageText>) {
        self.changed();
        self.native.insert(page, text);
    }

    pub(crate) fn remove(&mut self, page: &usize) {
        self.changed();
        self.native.remove(page);
    }

    pub(crate) fn clear(&mut self) {
        self.changed();
        self.native.clear();
    }

    pub(crate) fn keys(&self) -> impl Iterator<Item = &usize> {
        self.native.keys()
    }

    pub(crate) fn len(&self) -> usize {
        self.keys().count()
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.native.is_empty()
    }

    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&usize, &mut Arc<PageText>) -> bool) {
        // Native text can be reconstructed by the local renderer after eviction.
        let before = self.native.len();
        self.native.retain(|page, text| keep(page, text));
        if self.native.len() != before {
            self.changed();
        }
    }
}
