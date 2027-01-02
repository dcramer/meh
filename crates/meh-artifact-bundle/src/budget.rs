use crate::data_uri;
use std::cell::Cell;

pub(crate) struct InlineBudget {
    left: Cell<Option<usize>>,
}

impl InlineBudget {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            left: Cell::new(Some(limit)),
        }
    }

    pub(crate) fn spend(&self, bytes: usize) -> bool {
        let left = self.left.get().and_then(|left| left.checked_sub(bytes));
        self.left.set(left);
        left.is_some()
    }

    pub(crate) fn data_uri(&self, mime: &str, bytes: &[u8]) -> Option<String> {
        self.spend(bytes.len().div_ceil(3) * 4)
            .then(|| data_uri(mime, bytes))
    }

    pub(crate) fn is_exceeded(&self) -> bool {
        self.left.get().is_none()
    }
}
