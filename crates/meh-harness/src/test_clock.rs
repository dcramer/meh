use std::cell::Cell;

thread_local! {
    static NOW_MS: Cell<Option<u64>> = const { Cell::new(None) };
}

pub fn set(now_ms: u64) {
    NOW_MS.set(Some(now_ms));
}

pub fn now_ms() -> Option<u64> {
    NOW_MS.get()
}
