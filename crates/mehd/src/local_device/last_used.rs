use crate::now_ms;
use std::{
    fs::{self, File, TryLockError},
    io,
    os::unix::fs::MetadataExt,
    path::Path,
    time::Duration,
};

const FILE: &str = ".used";
const COMING: &str = ".used.coming";

pub fn is_now(folder: &Path) -> io::Result<()> {
    let coming = folder.join(COMING);
    fs::write(&coming, now_ms().to_string())?;
    fs::rename(coming, folder.join(FILE))
}

pub fn hold(folder: &Path) -> io::Result<File> {
    if let Some(parent) = folder.parent() {
        fs::create_dir_all(parent)?;
    }
    loop {
        match fs::create_dir(folder) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
            _ => {}
        }
        let held = match File::open(folder) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            held => held?,
        };
        held.lock()?;
        if is_still_there(&held, folder)? {
            return Ok(held);
        }
    }
}

pub fn hold_if_unused(folder: &Path, within: Duration) -> io::Result<Option<File>> {
    let held = match File::open(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        held => held?,
    };
    match held.try_lock() {
        Err(TryLockError::WouldBlock) => return Ok(None),
        held => held?,
    }
    let can_go = is_still_there(&held, folder)? && !is_within(folder, within);
    Ok(can_go.then_some(held))
}

fn is_still_there(held: &File, folder: &Path) -> io::Result<bool> {
    let held = held.metadata()?;
    match fs::metadata(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        there => there.map(|there| (there.dev(), there.ino()) == (held.dev(), held.ino())),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    #[test]
    fn only_a_folder_that_nobody_holds_or_used_lately_can_go() {
        let all = meh_testing::TestDir::new();
        let [one, another] = ["one", "another"].map(|name| all.join(name));
        let held = hold(&one).unwrap();
        hold(&another).unwrap();
        assert!(hold_if_unused(&one, DAY).unwrap().is_none(), "it's held");
        assert!(hold_if_unused(&another, DAY).unwrap().is_some());

        is_now(&one).unwrap();
        drop(held);
        assert!(hold_if_unused(&one, DAY).unwrap().is_none(), "it was used");
        was_long_ago(&one);
        assert!(hold_if_unused(&one, DAY).unwrap().is_some());
        fs::remove_dir_all(&one).unwrap();
        assert!(hold_if_unused(&one, DAY).unwrap().is_none(), "it went");
    }

    #[test]
    fn who_waited_for_a_folder_that_went_holds_the_one_thats_there_now() {
        let all = meh_testing::TestDir::new();
        let one = all.join("one");
        let goes = hold(&one).unwrap();
        std::thread::scope(|threads| {
            let waits = threads.spawn(|| hold(&one).unwrap());
            fs::remove_dir_all(&one).unwrap();
            drop(goes);
            let held = waits.join().unwrap();
            assert!(is_still_there(&held, &one).unwrap());
        });
    }
}
