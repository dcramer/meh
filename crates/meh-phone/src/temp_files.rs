use std::{
    collections::VecDeque,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

const FOLDER: &str = "handed";
const MOST_BYTES: usize = 100_000_000;
const MOST_FILES: usize = 64;

#[derive(Default)]
struct Files {
    is_over: bool,
    last: u64,
    kept: VecDeque<(PathBuf, usize)>,
}

#[derive(Clone)]
pub struct Handed {
    folder: PathBuf,
    files: Arc<Mutex<Files>>,
}

pub struct AllHanded {
    pub to_read_once: Handed,
    pub to_a_panel: Handed,
}

impl AllHanded {
    pub fn new(home: &Path) -> Self {
        let folder = home.join(FOLDER);
        let _ = std::fs::remove_dir_all(&folder);
        let into = |name| Handed {
            folder: folder.join(name),
            files: Arc::default(),
        };
        Self {
            to_read_once: into("once"),
            to_a_panel: into("panel"),
        }
    }

    pub fn forgets(&mut self) {
        self.to_read_once.forgets();
        self.to_a_panel.forgets();
    }
}

impl Handed {
    fn files(&self) -> MutexGuard<'_, Files> {
        self.files.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn forgets(&mut self) {
        let last = {
            let mut files = self.files();
            files.is_over = true;
            for (path, _) in files.kept.drain(..) {
                let _ = std::fs::remove_file(path);
            }
            files.last
        };
        let next = Files {
            last,
            ..Files::default()
        };
        self.files = Arc::new(Mutex::new(next));
    }

    pub fn over(&self, bytes: &[u8]) -> io::Result<PathBuf> {
        let mut files = self.files();
        if files.is_over {
            return Err(io::Error::other("its gateway was left"));
        }
        files.last += 1;
        let path = self.folder.join(files.last.to_string());
        std::fs::create_dir_all(&self.folder)?;
        std::fs::write(&path, bytes)?;
        files.kept.push_back((path.clone(), bytes.len()));
        let is_over = |kept: &VecDeque<(PathBuf, usize)>| {
            let size: usize = kept.iter().map(|(_, size)| size).sum();
            kept.len() > MOST_FILES || size > MOST_BYTES
        };
        while files.kept.len() > 1 && is_over(&files.kept) {
            if let Some((oldest, _)) = files.kept.pop_front() {
                let _ = std::fs::remove_file(oldest);
            }
        }
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_files_stay_and_none_after_a_restart() {
        let home = meh_testing::TestDir::new();
        let handed = AllHanded::new(&home);
        let open = handed.to_a_panel.over(b"open").unwrap();
        let once = &handed.to_read_once;
        let paths: Vec<_> = (0..=MOST_FILES)
            .map(|at| once.over(&[at as u8]).unwrap())
            .collect();
        assert!(!paths[0].exists());
        assert_eq!(std::fs::read(&paths[1]).unwrap(), [1]);
        assert_eq!(std::fs::read(&open).unwrap(), b"open");
        AllHanded::new(&home);
        assert!(paths.iter().chain([&open]).all(|path| !path.exists()));
    }

    #[test]
    fn none_stay_once_its_gateway_is_left() {
        let home = meh_testing::TestDir::new();
        let mut handed = AllHanded::new(&home);
        let before = [&handed.to_read_once, &handed.to_a_panel].map(Handed::clone);
        let paths = before.each_ref().map(|its| its.over(b"a picture").unwrap());
        handed.forgets();
        assert!(paths.iter().all(|path| !path.exists()));
        assert!(before[0].over(b"one that comes late").is_err());
        let next = handed.to_read_once.over(b"another").unwrap();
        assert!(next.exists());
        assert!(!paths.contains(&next));
    }
}
