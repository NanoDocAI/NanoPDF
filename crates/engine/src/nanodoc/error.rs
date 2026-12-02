//! Block preparation failures shared by desktop and headless consumers.
use nanodoc_client::selection::SelectionError;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SelectionFailure {
    #[error("NanoDoc data error: {0}. Existing reading data is retained.")]
    Data(&'static str),
    #[error("NanoDoc quantity or structure limit exceeded: {0}. Existing reading data is retained.")]
    StructureLimit(&'static str),
    #[error("NanoDoc computation limit exceeded: {0}. Existing reading data is retained.")]
    WorkLimit(&'static str),
    #[error("NanoDoc memory limit exceeded: {0}. Existing reading data is retained.")]
    MemoryLimit(&'static str),
    #[error("PDF page geometry error: {0}. Existing reading data is retained.")]
    PageGeometry(&'static str),
}

impl From<SelectionError> for SelectionFailure {
    fn from(error: SelectionError) -> Self {
        match error {
            SelectionError::Geometry(reason) => Self::Data(reason),
            SelectionError::Limit(reason) => Self::StructureLimit(reason),
            SelectionError::WorkLimit(reason) => Self::WorkLimit(reason),
            SelectionError::MemoryLimit(reason) => Self::MemoryLimit(reason),
        }
    }
}
