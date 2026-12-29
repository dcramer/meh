use meh_daemon_common::home::Home;
use meh_telemetry::MakeWriter;
use rustix::fs::{Stat, fstat, stat};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

const MOST: u64 = 10 * 1024 * 1024;

pub fn file(home: &Home) -> PathBuf {
    home.0.join("mehd.log")
}

fn older(file: &Path) -> PathBuf {
    file.with_extension("log.1")
}

pub struct Log {
    file: PathBuf,
    rotates: bool,
    swapping: Mutex<()>,
}

impl Log {
    pub fn of(home: &Home) -> Self {
        Self {
            file: file(home),
            rotates: true,
            swapping: Mutex::default(),
        }
    }

    pub fn follow(home: &Home) -> Self {
        Self {
            file: file(home),
            rotates: false,
            swapping: Mutex::default(),
        }
    }

    pub fn swap_when_full(&self) {
        if !self.rotates {
            if !is_where_errors_go(&self.file) {
                let _one_at_a_time = self.swapping.lock().unwrap_or_else(PoisonError::into_inner);
                if !is_where_errors_go(&self.file) {
                    let _ = reopen(&self.file);
                }
            }
            return;
        }
        if is_full(MOST) {
            let _one_at_a_time = self.swapping.lock().unwrap_or_else(PoisonError::into_inner);
            if is_full(MOST) && is_where_errors_go(&self.file) {
                let _ = swap(&self.file);
            }
        }
    }
}

impl<'a> MakeWriter<'a> for Log {
    type Writer = io::Stderr;

    fn make_writer(&'a self) -> Self::Writer {
        self.swap_when_full();
        io::stderr()
    }
}

fn is_full(most: u64) -> bool {
    fstat(io::stderr()).is_ok_and(|own| u64::try_from(own.st_size).is_ok_and(|size| size > most))
}

fn is_where_errors_go(file: &Path) -> bool {
    let (Ok(own), Ok(there)) = (fstat(io::stderr()), stat(file)) else {
        return false;
    };
    are_same(&own, &there)
}

fn are_same(one: &Stat, other: &Stat) -> bool {
    (one.st_dev, one.st_ino) == (other.st_dev, other.st_ino)
}

fn reopen(file: &Path) -> io::Result<()> {
    let new = OpenOptions::new().create(true).append(true).open(file)?;
    rustix::stdio::dup2_stderr(new)?;
    Ok(())
}

fn swap(file: &Path) -> io::Result<()> {
    let older = older(file);
    fs::rename(file, &older)?;
    let new = OpenOptions::new().create(true).append(true).open(file);
    let swapped = new.and_then(|new| Ok(rustix::stdio::dup2_stderr(new)?));
    if swapped.is_err() {
        return fs::rename(&older, file);
    }
    cut(&older, MOST)
}

fn cut(file: &Path, most: u64) -> io::Result<()> {
    let mut file = OpenOptions::new().read(true).write(true).open(file)?;
    if file.metadata()?.len() <= most * 2 {
        return Ok(());
    }
    let end = tail(&mut file, most)?;
    let whole = end.iter().position(|byte| *byte == b'\n');
    file.set_len(0)?;
    file.rewind()?;
    file.write_all(&end[whole.map_or(0, |at| at + 1)..])
}

fn tail(file: &mut File, most: u64) -> io::Result<Vec<u8>> {
    let end = file.metadata()?.len();
    file.seek(SeekFrom::Start(end.saturating_sub(most)))?;
    let mut text = vec![];
    file.read_to_end(&mut text)?;
    Ok(text)
}

pub struct Reader {
    path: PathBuf,
    file: File,
}

impl Reader {
    pub fn open(home: &Home, most: u64) -> io::Result<(Self, Vec<u8>)> {
        let path = file(home);
        let mut file = File::open(&path)?;
        let mut text = tail(&mut file, most)?;
        let left = most.saturating_sub(text.len() as u64);
        if left > 0
            && let Ok(mut older) = File::open(older(&path))
            && !are_same(&fstat(&older)?, &fstat(&file)?)
        {
            let mut all = tail(&mut older, left)?;
            all.append(&mut text);
            text = all;
        }
        Ok((Self { path, file }, text))
    }

    pub fn more(&mut self) -> io::Result<Vec<u8>> {
        let next = File::open(&self.path).ok();
        let mut text = vec![];
        if self.file.metadata()?.len() < self.file.stream_position()? {
            self.file.rewind()?;
        }
        self.file.read_to_end(&mut text)?;
        if let Some(mut next) = next
            && !are_same(&fstat(&next)?, &fstat(&self.file)?)
        {
            next.read_to_end(&mut text)?;
            self.file = next;
        }
        Ok(text)
    }
}

pub fn latest(home: &Home, most: u64) -> String {
    let text = Reader::open(home, most).map(|(_, text)| text);
    String::from_utf8_lossy(&text.unwrap_or_default()).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> meh_testing::Scoped<Home> {
        meh_testing::TestDir::new().holds(Home)
    }

    fn add(home: &Home, text: &str) {
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(file(home));
        log.unwrap().write_all(text.as_bytes()).unwrap();
    }

    #[test]
    fn the_latest_lines_are_found_on_both_sides_of_a_swap() {
        let home = home();
        add(&home, "one\ntwo\n");
        fs::rename(file(&home), older(&file(&home))).unwrap();
        add(&home, "three\n");
        assert_eq!(latest(&home, 1000), "one\ntwo\nthree\n");
        assert_eq!(latest(&home, 10), "two\nthree\n");
        assert_eq!(latest(&home, 6), "three\n");
    }

    #[test]
    fn following_it_misses_nothing_when_it_is_swapped() {
        let home = home();
        add(&home, "one\n");
        let (mut reader, text) = Reader::open(&home, 1000).unwrap();
        assert_eq!(text, b"one\n");
        add(&home, "two\n");
        assert_eq!(reader.more().unwrap(), b"two\n");
        add(&home, "three\n");
        fs::rename(file(&home), older(&file(&home))).unwrap();
        assert_eq!(reader.more().unwrap(), b"three\n");
        add(&home, "four\n");
        assert_eq!(reader.more().unwrap(), b"four\n");
        assert_eq!(reader.more().unwrap(), b"");
        fs::write(file(&home), "5\n").unwrap();
        assert_eq!(reader.more().unwrap(), b"5\n");
    }

    #[test]
    fn one_that_grew_for_years_is_cut_to_its_latest_whole_lines() {
        let home = home();
        add(&home, "one\ntwo\nthree\nfour\n");
        cut(&file(&home), 10).unwrap();
        assert_eq!(latest(&home, 1000), "one\ntwo\nthree\nfour\n");
        cut(&file(&home), 7).unwrap();
        assert_eq!(latest(&home, 1000), "four\n");
    }
}
