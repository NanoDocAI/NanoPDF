use super::{Args, Automation, Result, ToolError, Value, failed, json};
use nanopdf_engine::clipboard::{ClipboardError, ClipboardFragment, ClipboardSelection};
#[cfg(not(target_arch = "wasm32"))]
use nanopdf_engine::nanodoc::MAX_SESSION_BYTES;
use nanopdf_engine::nanodoc::{NanoDocSelection, NanoDocSettings, TextSelection};

impl Automation {
    pub(crate) fn nanodoc_website_tool(&self, a: &Args) -> Result<Value> {
        if a.opt_bool("accept_network")? != Some(true) {
            return Err(ToolError::InvalidArgs("pass accept_network: true to find the NanoDoc official website; no PDF is uploaded".into()));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let config = match &self.nanodoc_login_config {
                Some(config) => config.clone(),
                None => nanopdf_engine::nanodoc::NanoDocLoginConfig::default_sites().map_err(failed)?,
            };
            let url = nanopdf_engine::links::nanodoc_website(&config).map_err(|_| failed("Couldn't find the NanoDoc website. Please try again."))?;
            Ok(json!({"url": url}))
        }
        #[cfg(target_arch = "wasm32")]
        Err(failed("Opening the NanoDoc website requires the native client"))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn checked_nanodoc_cache(&self) -> Result<nanopdf_engine::nanodoc::NanoDocCache> {
        if let Some(directory) = self.nanodoc_cache.directory() {
            let path = directory.to_str().ok_or_else(|| failed("NanoDoc cache path is not UTF-8"))?;
            self.resolve_for(path, super::file_access::Access::Read, true)?;
            self.resolve(path, true)?;
        }
        Ok(self.nanodoc_cache.clone())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn checked_nanodoc_diff_cache(&self) -> Result<nanopdf_engine::nanodoc::DiffCache> {
        if let Some(directory) = self.nanodoc_diff_cache.directory() {
            let path = directory.to_str().ok_or_else(|| failed("NanoDoc diff cache path is not UTF-8"))?;
            self.resolve_for(path, super::file_access::Access::Read, true)?;
            self.resolve(path, true)?;
        }
        Ok(self.nanodoc_diff_cache.clone())
    }

    pub(crate) fn nanodoc_cache_tool(&mut self, a: &Args) -> Result<Value> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            match a.str("action")? {
                "configure" => {
                    let path = a.str("path")?;
                    let directory = self.resolve(path, true)?;
                    self.resolve_for(path, super::file_access::Access::Read, true)?;
                    self.nanodoc_diff_cache = nanopdf_engine::nanodoc::DiffCache::persistent(directory.join("diff"));
                    self.nanodoc_cache = nanopdf_engine::nanodoc::NanoDocCache::persistent(directory);
                }
                "status" | "clear" => {
                    if a.opt_str("path")?.is_some() {
                        return Err(ToolError::InvalidArgs("path is only allowed for action configure".into()));
                    }
                }
                _ => return Err(ToolError::InvalidArgs("action must be status, clear or configure".into())),
            }
            let cache = self.checked_nanodoc_cache()?;
            let diff_cache = self.checked_nanodoc_diff_cache()?;
            let busy =
                if a.str("action")? == "clear" { cache.clear().map_err(failed)?.saturating_add(diff_cache.clear().map_err(failed)?) } else { 0 };
            let mut status = cache.status().map_err(failed)?;
            status["busy_tasks_retained"] = json!(busy);
            Ok(status)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = a;
            Err(failed("NanoDoc caching is available only in the native client"))
        }
    }
    /// Host-only discovery/site configuration. Tool arguments cannot change trusted endpoints.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_nanodoc_login_config(mut self, config: nanopdf_engine::nanodoc::NanoDocLoginConfig) -> Self {
        self.nanodoc_login_config = Some(config);
        self
    }

    /// Session-only host configuration. No upload starts until `nanodoc_parse` is called.
    pub fn with_nanodoc_settings(mut self, settings: NanoDocSettings) -> Self {
        self.nanodoc_settings = settings;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.nanodoc_account = None;
            self.nanodoc_comparisons.clear();
        }
        self.nanodoc_layers.clear();
        self
    }

    pub(crate) fn nanodoc_account_tool(&mut self, a: &Args) -> Result<Vec<crate::Content>> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            use nanopdf_engine::nanodoc::NanoDocAccountSession;
            let action = a.str("action")?;
            if matches!(action, "login" | "browser" | "google" | "refresh") && a.opt_bool("accept_network")? != Some(true) {
                return Err(ToolError::InvalidArgs(
                    "pass accept_network: true to look up the region and start a private NanoDoc login; no PDF is uploaded".into(),
                ));
            }
            let account = self.nanodoc_account.get_or_insert_with(|| NanoDocAccountSession::new(self.nanodoc_settings.base_url.clone()));
            let mut authorization_url = None;
            let result = match action {
                "status" => Ok(()),
                "login" => {
                    if account.signed_in() {
                        return Err(failed("sign out before switching accounts"));
                    }
                    account.cancel_login();
                    // Keep failures inside the result so the account's disabled settings
                    // are installed even if discovery fails (including a host-provided access token).
                    (|| {
                        let config = match &self.nanodoc_login_config {
                            Some(config) => config.clone(),
                            None => nanopdf_engine::nanodoc::NanoDocLoginConfig::default_sites().map_err(failed)?,
                        };
                        let selection = config.lookup_blocking().map_err(failed)?;
                        account.begin_selected_login(&config, selection).map_err(failed)
                    })()
                }
                "google"
                    if !account
                        .login_selection()
                        .is_some_and(|selection| selection.login_method() == nanopdf_engine::nanodoc::NanoDocLoginMethod::Google) =>
                {
                    Err(failed("select the Google site first, or use action browser for the selected site"))
                }
                "browser" | "google" => account
                    .begin_browser_login(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)))
                    .map(|url| {
                        authorization_url = Some(url);
                    })
                    .map_err(failed),
                "refresh" => account.refresh_oauth().map(|_| ()).map_err(failed),
                "poll" => account.poll_login().map(|_| ()).map_err(failed),
                "cancel" => {
                    account.cancel_login();
                    Ok(())
                }
                "enable" => account.set_enabled(true).map_err(failed),
                "disable" => account.set_enabled(false).map_err(failed),
                "logout" => account.sign_out().map_err(failed),
                _ => return Err(ToolError::InvalidArgs("unknown NanoDoc account action".into())),
            };
            if action != "status" {
                let settings = account.settings();
                if settings != self.nanodoc_settings {
                    self.nanodoc_settings = settings;
                    self.nanodoc_layers.clear();
                }
            }
            result?;
            let mut status = json!({"signed_in":account.signed_in(),"enabled":account.enabled(),"login_pending":account.login_pending(),"session_only":true,"reauthentication_required":account.reauthentication_required(),"display_name":account.display_name()});
            if let Some(selection) = account.login_selection() {
                use nanopdf_engine::nanodoc::{NanoDocLoginMethod, NanoDocSite};
                status["country_code"] = json!(selection.country_code());
                status["site"] = json!(match selection.site() {
                    NanoDocSite::Domestic => "domestic",
                    NanoDocSite::International => "international",
                });
                status["login_method"] = json!(match selection.login_method() {
                    NanoDocLoginMethod::Wechat => "wechat",
                    NanoDocLoginMethod::Google => "google",
                });
                status["login_available"] = json!(true);
            }
            if let Some(url) = authorization_url {
                status["authorization_url"] = json!(url);
                status["private_authorization_url"] = json!(true);
            }
            Ok(vec![crate::Content::Json(status)])
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = a;
            Err(failed("NanoDoc account login is available only in the native client"))
        }
    }

    pub(crate) fn nanodoc_status(&mut self, a: &Args) -> Result<Value> {
        self.prune_nanodoc();
        let doc = self.doc(a)?;
        let layer = self.nanodoc_layers.get(&doc.id);
        Ok(json!({"doc":doc.id.0,"configured":self.nanodoc_settings.is_enabled(),
            "mode":if layer.is_some() {"nanodoc"} else {"native"},
            "pages":layer.map(|layer| layer.layout_pages().map(|(page,blocks)| json!({"page":page+1,"blocks":blocks.len()})).collect::<Vec<_>>()).unwrap_or_default(),
            "view_rotations":layer.map(|layer| layer.view_rotations().iter().map(|(page,rotation)| json!({"page":page+1,"clockwise_degrees":rotation})).collect::<Vec<_>>()).unwrap_or_default(),
            "tables":layer.map_or(0,NanoDocSelection::table_count),
            "table_regions":layer.map(|layer| layer.tables().map(|table| json!({"table":table.index+1,"page":table.page+1,
                "rect":table.rect,"can_copy_whole":table.can_copy_whole})).collect::<Vec<_>>()).unwrap_or_default(),
            "retained_bytes":layer.map_or(0,NanoDocSelection::retained_bytes),
            "native_selection":true}))
    }

    pub(crate) fn prune_nanodoc(&mut self) {
        self.nanodoc_layers
            .retain(|id, layer| self.nanodoc_settings.is_enabled() && self.session.get(*id).is_some_and(|source| layer.is_current(source)));
    }

    pub(crate) fn nanodoc_parse(&mut self, a: &Args) -> Result<Value> {
        if a.opt_bool("accept_upload")? != Some(true) {
            return Err(ToolError::InvalidArgs("pass accept_upload: true to send this saved PDF to the configured NanoDoc gateway".into()));
        }
        self.prune_nanodoc();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let id = self.doc(a)?.id;
            let cache = self.checked_nanodoc_cache()?;
            if let Some(account) = self.nanodoc_account.as_mut().filter(|account| account.signed_in()) {
                self.nanodoc_settings = account.settings();
                if !self.nanodoc_settings.is_enabled() {
                    self.nanodoc_layers.clear();
                }
            }
            let scope = self
                .nanodoc_account
                .as_ref()
                .filter(|account| account.signed_in())
                .map(|account| account.cache_scope().to_owned())
                .unwrap_or_else(|| nanopdf_engine::nanodoc::NanoDocCache::credential_scope(&self.nanodoc_settings.access_token));
            let job = self
                .session
                .nanodoc_job(id, self.nanodoc_settings.clone())
                .map_err(failed)?
                .with_auth(self.nanodoc_account.as_ref().and_then(nanopdf_engine::nanodoc::NanoDocAccountSession::auth))
                .with_cache(cache.clone(), scope.clone(), a.opt_bool("force")?.unwrap_or(false));
            let mut result = job.clone().run_cached().map_err(failed)?;
            let source = self.session.get(id).ok_or_else(|| failed("no such document"))?;
            let used = self
                .nanodoc_layers
                .iter()
                .filter(|(other, _)| **other != id)
                .fold(0usize, |bytes, (_, layer)| bytes.saturating_add(layer.retained_bytes()));
            let prepare = |result: &nanopdf_engine::nanodoc::ParseResult| {
                let prepared = NanoDocSelection::from_result(source, result)?;
                if used.saturating_add(prepared.retained_bytes()) > MAX_SESSION_BYTES {
                    return Err(nanopdf_engine::nanodoc::SelectionFailure::MemoryLimit("64 MiB per session"));
                }
                Ok(prepared)
            };
            let mut prepared = prepare(&result.result);
            if prepared.is_err() && result.source != "uploaded" {
                result.reject().map_err(failed)?;
                result = job.with_cache(cache, scope, false).run_cached().map_err(failed)?;
                prepared = prepare(&result.result);
            }
            let prepared = prepared.map_err(|error| {
                // Report the selection reason even if local cleanup also fails.
                match result.reject() {
                    Ok(()) => failed(error),
                    Err(cleanup) => failed(format!("{error} {cleanup}")),
                }
            })?;
            self.nanodoc_layers.insert(id, prepared);
            let mut status = self.nanodoc_status(a)?;
            status["result_source"] = json!(result.source);
            status["cache_warning"] = json!(result.warning);
            Ok(status)
        }
        #[cfg(target_arch = "wasm32")]
        {
            Err(failed("NanoDoc uploads are available only in the native client"))
        }
    }

    pub(crate) fn nanodoc_clear(&mut self, a: &Args) -> Result<Value> {
        let id = self.doc(a)?.id;
        self.nanodoc_layers.remove(&id);
        self.nanodoc_status(a)
    }

    pub(crate) fn nanodoc_copy_table(&mut self, a: &Args) -> Result<Value> {
        self.prune_nanodoc();
        let id = self.doc_to_copy(a)?.id;
        let index = usize::try_from(a.int("table")?)
            .ok()
            .and_then(|v| v.checked_sub(1))
            .ok_or_else(|| ToolError::InvalidArgs("table positions start at 1; see nanodoc_status".into()))?;
        let layer = self.nanodoc_layers.get(&id).ok_or_else(|| failed("prepare NanoDoc blocks first; native selection is active"))?;
        let fragment = layer.whole_table_fragment(index).map_err(failed)?;
        let selection = ClipboardSelection::default().extend(vec![fragment]).map_err(failed)?;
        let mut result = clipboard_value(&selection)?;
        result["doc"] = json!(id.0);
        result["table"] = json!(index.saturating_add(1));
        result["scope"] = json!("whole_table");
        Ok(result)
    }

    pub(crate) fn nanodoc_layout(&mut self, a: &Args) -> Result<Value> {
        self.prune_nanodoc();
        let id = self.doc_to_copy(a)?.id;
        let page = self.page(a)?;
        let offset = usize::try_from(a.opt_int("offset")?.unwrap_or(0)).map_err(|_| ToolError::InvalidArgs("offset must be 0 or more".into()))?;
        let limit = usize::try_from(a.opt_int("limit")?.unwrap_or(2000))
            .ok()
            .filter(|limit| (1..=5000).contains(limit))
            .ok_or_else(|| ToolError::InvalidArgs("limit must be from 1 to 5000".into()))?;
        let layer = self.nanodoc_layers.get(&id).ok_or_else(|| failed("prepare NanoDoc blocks first; no element locations are available"))?;
        let blocks = layer.layout_regions(page);
        let total = blocks.len();
        let boxes: Vec<_> = blocks
            .iter()
            .skip(offset)
            .take(limit)
            .map(|block| {
                json!({
                    "kind":"layout", "element":block.element.saturating_add(1), "type":block.kind,
                    "order":block.order.saturating_add(1), "rect":block.rect, "quad":block.quad,
                    "text":block.text.as_ref(), "can_copy":layer.can_copy_element(block.element)
                })
            })
            .collect();
        let next = offset.saturating_add(boxes.len());
        Ok(json!({"doc":id.0,"page":page+1,"coordinate_space":"displayed_page_points", "layout_count":total,
            "total":total,"offset":offset,"next_offset":(next<total).then_some(next),"boxes":boxes}))
    }

    pub(crate) fn nanodoc_copy_element(&mut self, a: &Args) -> Result<Value> {
        self.prune_nanodoc();
        let id = self.doc_to_copy(a)?.id;
        let element = usize::try_from(a.int("element")?)
            .ok()
            .and_then(|index| index.checked_sub(1))
            .ok_or_else(|| ToolError::InvalidArgs("element IDs start at 1; see nanodoc_layout".into()))?;
        let layer = self.nanodoc_layers.get(&id).ok_or_else(|| failed("prepare NanoDoc blocks first"))?;
        if layer.element(element).is_none() {
            return Err(failed("no such element; see nanodoc_layout"));
        }
        let fragments = layer.whole_element_fragments(element).map_err(failed)?;
        let selection = ClipboardSelection::default().extend(fragments).map_err(failed)?;
        let mut result = clipboard_value(&selection)?;
        result["doc"] = json!(id.0);
        result["element"] = json!(element.saturating_add(1));
        result["scope"] = json!("whole_element");
        Ok(result)
    }

    pub(crate) fn nanodoc_select(&mut self, a: &Args) -> Result<Value> {
        self.prune_nanodoc();
        let id = self.doc_to_copy(a)?.id;
        let from_page = a.opt_int("from_page")?;
        let to_page = a.opt_int("to_page")?;
        if from_page.is_some() || to_page.is_some() {
            use nanopdf_engine::text_selection::{DocumentSelection, PageGlyphPosition};
            if a.opt_bool("all_pages")? == Some(true) || a.opt_int("page")?.is_some() || a.nums::<4>("rect")?.is_some() {
                return Err(ToolError::InvalidArgs("from_page/to_page cannot be combined with all_pages, page or rect".into()));
            }
            let index = |value: Option<i64>| {
                value
                    .and_then(|v| usize::try_from(v).ok())
                    .and_then(|v| v.checked_sub(1))
                    .ok_or_else(|| ToolError::InvalidArgs("cross-page selection requires from_page, from, to_page and to, all starting at 1".into()))
            };
            let selection = DocumentSelection {
                anchor: PageGlyphPosition { page: index(from_page)?, glyph: index(a.opt_int("from")?)? },
                focus: PageGlyphPosition { page: index(to_page)?, glyph: index(a.opt_int("to")?)? },
            };
            let count = self.doc_to_copy(a)?.info.pages.len();
            for endpoint in [selection.anchor, selection.focus] {
                if endpoint.page >= count {
                    return Err(ToolError::InvalidArgs(format!("page must be between 1 and {count}")));
                }
                let glyphs = self.page_texts(id, &[endpoint.page])?.first().map_or(0, |text| text.glyphs.len());
                if endpoint.glyph >= glyphs {
                    return Err(ToolError::InvalidArgs(format!("page {} has {glyphs} selectable glyphs", endpoint.page.saturating_add(1))));
                }
            }
            let filter = self.cross_page_copy_filter(id, selection.pages())?;
            let mut snapshot = ClipboardSelection::default();
            let mut modes = std::collections::BTreeSet::new();
            for page in selection.pages() {
                let Some(range) = selection.page_range(page) else { continue };
                let span = TextSelection::Run { from: range.start, to: range.end.map_or(usize::MAX, |end| end.saturating_sub(1)) };
                let (fragments, mode) = self.clipboard_page(id, page, span, filter.as_ref())?;
                snapshot = snapshot.extend(fragments).map_err(failed)?;
                modes.insert(mode);
            }
            let mut result = clipboard_value(&snapshot)?;
            result["doc"] = json!(id.0);
            result["scope"] = json!("page_range");
            result["mode"] = json!(if modes.len() > 1 { "mixed" } else { modes.first().copied().unwrap_or("native") });
            return Ok(result);
        }
        if a.opt_bool("all_pages")? == Some(true) {
            if a.opt_int("page")?.is_some() || a.nums::<4>("rect")?.is_some() || a.opt_int("from")?.is_some() || a.opt_int("to")?.is_some() {
                return Err(ToolError::InvalidArgs("all_pages cannot be combined with page, rect, from or to".into()));
            }
            let count = self.doc_to_copy(a)?.info.pages.len();
            let filter = self.cross_page_copy_filter(id, 0..count)?;
            let mut snapshot = ClipboardSelection::default();
            let mut modes = std::collections::BTreeSet::new();
            for page in 0..count {
                let (fragments, mode) = self.clipboard_page(id, page, TextSelection::Run { from: 0, to: usize::MAX }, filter.as_ref())?;
                snapshot = snapshot.extend(fragments).map_err(failed)?;
                modes.insert(mode);
            }
            let mut result = clipboard_value(&snapshot)?;
            result["doc"] = json!(id.0);
            result["scope"] = json!("whole_document");
            result["mode"] = json!(if modes.len() > 1 { "mixed" } else { modes.first().copied().unwrap_or("native") });
            return Ok(result);
        }
        let page = self.page(a)?;
        let rect = a.nums::<4>("rect")?;
        let from = a.opt_int("from")?;
        let to = a.opt_int("to")?;
        if rect.is_some() && (from.is_some() || to.is_some()) || from.is_some() != to.is_some() {
            return Err(ToolError::InvalidArgs("choose rect, both from/to, or neither for the whole page".into()));
        }
        let selection = if let Some(rect) = rect {
            let rect = rect.map(|v| v as f32);
            if !rect.iter().all(|v| v.is_finite()) || rect[0] == rect[2] || rect[1] == rect[3] {
                return Err(ToolError::InvalidArgs("rect must have finite, nonzero sides in displayed points".into()));
            }
            TextSelection::Rect(rect)
        } else if let (Some(from), Some(to)) = (from, to) {
            let index =
                |v| usize::try_from(v).ok().and_then(|v| v.checked_sub(1)).ok_or_else(|| ToolError::InvalidArgs("glyph positions start at 1".into()));
            TextSelection::Run { from: index(from)?, to: index(to)? }
        } else {
            TextSelection::Run { from: 0, to: usize::MAX }
        };
        let (fragments, mode) = self.clipboard_page(id, page, selection, None)?;
        let snapshot = ClipboardSelection::default().extend(fragments).map_err(failed)?;
        let mut result = clipboard_value(&snapshot)?;
        result["doc"] = json!(id.0);
        result["page"] = json!(page.saturating_add(1));
        result["mode"] = json!(mode);
        Ok(result)
    }

    fn cross_page_copy_filter(
        &mut self,
        id: nanopdf_engine::DocId,
        pages: impl IntoIterator<Item = usize>,
    ) -> Result<Option<nanopdf_engine::text_selection::CrossPageCopyFilter>> {
        let mut filter = nanopdf_engine::text_selection::CrossPageCopyFilter::default();
        let mut count = 0usize;
        for page in pages {
            let text = self.effective_copy_text(id, page)?;
            let doc = self.session.get(id).ok_or_else(|| failed("no such document"))?;
            let height = doc.info.pages.get(page).map_or(0.0, |info| info.height);
            filter.observe(page, &text, height);
            count = count.saturating_add(1);
        }
        Ok((count > 1).then_some(filter))
    }

    fn effective_copy_text(&mut self, id: nanopdf_engine::DocId, page: usize) -> Result<std::sync::Arc<nanopdf_render::PageText>> {
        self.page_texts(id, &[page])?.into_iter().next().ok_or_else(|| failed("text extraction returned no page"))
    }

    fn clipboard_page(
        &mut self,
        id: nanopdf_engine::DocId,
        page: usize,
        selection: TextSelection,
        filter: Option<&nanopdf_engine::text_selection::CrossPageCopyFilter>,
    ) -> Result<(Vec<ClipboardFragment>, &'static str)> {
        let text = self.effective_copy_text(id, page)?;
        let mode = "native";
        if let Some(filter) = filter {
            let doc = self.session.get(id).ok_or_else(|| failed("no such document"))?;
            let height = doc.info.pages.get(page).map_or(0.0, |info| info.height);
            let TextSelection::Run { from, to } = selection else { return Err(failed("cross-page copying requires a glyph range")) };
            let range = from.min(to)..from.max(to).saturating_add(1).min(text.glyphs.len());
            let indices = filter.indices(&text, height, range);
            return Ok((nanopdf_engine::text_selection::selected_fragments(&text, &indices).map_err(failed)?, mode));
        }
        let fragments = vec![ClipboardFragment::Text(selection.text(&text))];
        Ok((fragments, mode))
    }
}

/// Optional serializers and explicit source export fail independently of readable text.
fn clipboard_value(selection: &ClipboardSelection) -> Result<Value> {
    let built = match selection.build() {
        Ok(built) => built,
        Err(ClipboardError::EmptySelection) => {
            return Ok(json!({"text":"","plain_text":"","html":null,"rtf":null,"tsv":null,"markup":null,"diagnostics":[]}));
        }
        Err(error) => return Err(failed(error)),
    };
    let mut diagnostics: Vec<_> =
        built.diagnostics.iter().map(|diagnostic| json!({"format":diagnostic.format.name(),"reason":diagnostic.error.to_string()})).collect();
    let markup = match selection.markup() {
        Ok(markup) => Some(markup),
        Err(error) => {
            diagnostics.push(json!({"format":"markup","reason":error.to_string()}));
            None
        }
    };
    let copy = built.payload;
    Ok(json!({"text":copy.plain_text,"plain_text":copy.plain_text,"html":copy.html,"rtf":copy.rtf,"tsv":copy.tsv,
        "markup":markup,"format":if copy.html.is_some() {"html"} else {"plain_text"},"text_format":"plain_text","diagnostics":diagnostics}))
}
