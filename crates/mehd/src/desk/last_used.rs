use crate::now_ms;
use std::{fs, io, path::Path, time::Duration};

const FILE: &str = ".used";

pub fn is_now(folder: &Path) -> io::Result<()> {
    fs::write(folder.join(FILE), now_ms().to_string())
}

pub fn is_within(folder: &Path, within: Duration) -> bool {
    let used = fs::read_to_string(folder.join(FILE)).ok();
    let used = used.and_then(|used| used.parse::<u64>().ok());
    let oldest = now_ms().saturating_sub(within.as_millis() as u64);
    used.is_some_and(|used| used >= oldest)
}

#[cfg(test)]
pub fn was_long_ago(folder: &Path) {
    fs::write(folder.join(FILE), "1").unwrap();
}
