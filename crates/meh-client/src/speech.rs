mod neural;
mod transcript_edit;
mod vocabulary;

pub use transcript_edit::TranscriptBuffer;
pub use vocabulary::Vocabulary;

use meh_link::{
    release::FetchError,
    resumable_download::{ResumableDownload, part_of},
};
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Listener {
    ParakeetUltra,
    NemotronUnified,
    NemotronNeural,
}

pub struct File {
    path: &'static str,
    sum: &'static str,
    bytes: u64,
}

impl Listener {
    pub const ALL: [Self; 3] = [
        Self::ParakeetUltra,
        Self::NemotronUnified,
        Self::NemotronNeural,
    ];
    pub const ON_A_COMPUTER: [Self; 2] = [Self::ParakeetUltra, Self::NemotronUnified];

    pub fn name(self) -> &'static str {
        match self {
            Self::ParakeetUltra => "Parakeet Ultra",
            Self::NemotronUnified | Self::NemotronNeural => "Nemotron Unified",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Self::ParakeetUltra => "Writes when you stop. The most accurate.",
            Self::NemotronUnified | Self::NemotronNeural => {
                "Writes while you talk. Best at English."
            }
        }
    }

    fn from(self) -> &'static str {
        match self {
            Self::ParakeetUltra => {
                "https://huggingface.co/handy-computer/parakeet-ultra-gguf/resolve/a1539be1b849ea7463b88343e5277b373d0c4ea9"
            }
            Self::NemotronUnified => {
                "https://huggingface.co/handy-computer/nemotron-labs-unified-asr-0.6b-gguf/resolve/b4e9896606dea32ab54d35ad8751e54864fb1af2"
            }
            Self::NemotronNeural => neural::FROM,
        }
    }

    fn files(self) -> &'static [File] {
        match self {
            Self::ParakeetUltra => &[File {
                path: "parakeet-ultra-Q4_K_M.gguf",
                sum: "c69b7a5f9071a7afd8a1818ef7ae542c386c4b01ed0cac380c19a99947646bf9",
                bytes: 486_280_096,
            }],
            Self::NemotronUnified => &[File {
                path: "nemotron-labs-unified-asr-0.6b-Q4_K_M.gguf",
                sum: "60135c7fea8cfcce6df60da3edfc2de7cd372238b6dc32f8308d1e1b78eb3e21",
                bytes: 485_229_440,
            }],
            Self::NemotronNeural => &neural::FILES,
        }
    }

    fn folder(self) -> Option<&'static str> {
        (self == Self::NemotronNeural).then_some("nemotron-neural")
    }

    pub fn bytes(self) -> u64 {
        self.files().iter().map(|file| file.bytes).sum()
    }
}

#[derive(Clone, Debug)]
pub struct Models {
    folder: PathBuf,
    from: Option<String>,
}

impl Models {
    pub fn new(app: &Path) -> Self {
        Self {
            folder: app.join("speech"),
            from: std::env::var("MEH_SPEECH_MODELS").ok(),
        }
    }

    pub fn path(&self, listener: Listener) -> PathBuf {
        match listener.folder() {
            Some(folder) => self.folder.join(folder),
            None => self.folder.join(listener.files()[0].path),
        }
    }

    pub fn files(&self, listener: Listener) -> impl Iterator<Item = (PathBuf, u64)> {
        let folder = self.folder_of(listener.folder());
        let files = listener.files().iter();
        files.map(move |file| (folder.join(file.path), file.bytes))
    }

    fn folder_of(&self, inside: Option<&str>) -> PathBuf {
        inside.map_or_else(|| self.folder.clone(), |it| self.folder.join(it))
    }

    pub fn has(&self, listener: Listener) -> bool {
        self.files(listener)
            .all(|(place, bytes)| is_whole(&place, bytes))
    }

    pub async fn download(
        &self,
        listener: Listener,
        tells: impl FnMut(u8),
    ) -> Result<(), FetchError> {
        let from = self.from.as_deref().unwrap_or_else(|| listener.from());
        self.fetch(from, listener.files(), listener.folder(), tells)
            .await
    }

    async fn fetch(
        &self,
        from: &str,
        files: &[File],
        folder: Option<&str>,
        mut tells: impl FnMut(u8),
    ) -> Result<(), FetchError> {
        let to = self.folder_of(folder);
        let all: u64 = files.iter().map(|file| file.bytes).sum();
        let (mut before, mut last) = (0, None);
        for file in files {
            let place = to.join(file.path);
            if !is_whole(&place, file.bytes) {
                if let Some(folder) = place.parent() {
                    tokio::fs::create_dir_all(folder).await?;
                }
                let url = format!("{from}/{}", file.path);
                let large = ResumableDownload {
                    url: &url,
                    sum: file.sum,
                    bytes: file.bytes,
                };
                let fetches = large.fetch(&place, |has| {
                    let percent = ((before + has) * 100 / all) as u8;
                    if last.replace(percent) != Some(percent) {
                        tells(percent);
                    }
                });
                fetches.await?;
            }
            before += file.bytes;
        }
        Ok(())
    }

    pub fn remove_unused(&self, wanted: Option<Listener>) -> io::Result<()> {
        let mut unused = Listener::ALL.to_vec();
        unused.retain(|listener| Some(*listener) != wanted);
        for listener in unused {
            remove(&part_of(&self.path(listener)))?;
            remove(&self.path(listener))?;
        }
        Ok(())
    }

    pub fn has_half(&self, listener: Listener) -> bool {
        part_of(&self.path(listener)).exists()
    }

    pub fn drop_half(&self, listener: Listener) -> io::Result<()> {
        if listener.folder().is_some() && !self.has(listener) {
            remove(&self.path(listener))?;
        }
        remove(&part_of(&self.path(listener)))
    }
}

fn is_whole(place: &Path, bytes: u64) -> bool {
    std::fs::metadata(place).is_ok_and(|found| found.len() == bytes)
}

fn remove(at: &Path) -> io::Result<()> {
    let removed = if at.is_dir() {
        std::fs::remove_dir_all(at)
    } else {
        std::fs::remove_file(at)
    };
    match removed {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

pub fn why_not(error: &FetchError) -> String {
    match error {
        FetchError::Unreachable(_) | FetchError::Io(_) => error.to_string(),
        FetchError::Download { .. } => "the download broke off".into(),
        FetchError::Checksum(_) | FetchError::TooBig(_) => "what arrived isn't the model".into(),
    }
}

pub fn used(wanted: Option<Listener>, there: &[Listener]) -> Option<Listener> {
    let wanted = wanted?;
    let has_it = there.contains(&wanted);
    has_it.then_some(wanted).or_else(|| there.first().copied())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    #[test]
    fn the_last_one_goes_on_until_the_one_you_chose_is_there() {
        use Listener::{NemotronUnified as Live, ParakeetUltra as Accurate};
        assert_eq!(used(Some(Live), &[Accurate, Live]), Some(Live));
        assert_eq!(used(Some(Live), &[Accurate]), Some(Accurate));
        assert_eq!(used(Some(Live), &[]), None);
        assert_eq!(used(None, &[Accurate, Live]), None, "it's off");
    }

    #[test]
    fn only_the_one_you_use_stays_on_disk() {
        let app = meh_testing::TestDir::new();
        let models = Models::new(&app);
        models.remove_unused(None).unwrap();
        let paths = Listener::ON_A_COMPUTER.map(|listener| models.path(listener));
        std::fs::create_dir_all(paths[0].parent().unwrap()).unwrap();
        for path in &paths {
            std::fs::write(part_of(path), "half").unwrap();
            let whole = std::fs::File::create(path).unwrap();
            whole.set_len(Listener::ON_A_COMPUTER[0].bytes()).unwrap();
        }
        assert!(models.has(Listener::ON_A_COMPUTER[0]));
        assert!(
            !models.has(Listener::ON_A_COMPUTER[1]),
            "it isn't the right size"
        );
        models
            .remove_unused(Some(Listener::ON_A_COMPUTER[0]))
            .unwrap();
        assert!(paths[0].exists() && part_of(&paths[0]).exists());
        assert!(!paths[1].exists() && !part_of(&paths[1]).exists());
        models.remove_unused(None).unwrap();
        assert!(!paths[0].exists() && !part_of(&paths[0]).exists());
    }

    const HELLO: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    async fn a_site() -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(vec![]));
        let hears = asked.clone();
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut said = [0; 1024];
                let read = socket.read(&mut said).await.unwrap();
                let said = String::from_utf8_lossy(&said[..read]);
                let path = said.split(' ').nth(1).unwrap().to_owned();
                hears.lock().unwrap().push(path);
                let all = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello";
                socket.write_all(all.as_bytes()).await.unwrap();
            }
        });
        (url, asked)
    }

    #[tokio::test]
    async fn a_model_of_many_files_gets_the_ones_it_misses_and_checks_each() {
        let app = meh_testing::TestDir::new();
        let models = Models::new(&app);
        let (from, asked) = a_site().await;
        let file = |path, sum| File {
            path,
            sum,
            bytes: 5,
        };
        let wrong = [file("a", HELLO), file("in/b", "0000")];
        let refused = models.fetch(&from, &wrong, Some("many"), |_| {}).await;
        assert!(
            matches!(refused, Err(FetchError::Checksum(_))),
            "{refused:?}"
        );
        assert!(!app.join("speech/many/in/b").exists());
        let right = [file("a", HELLO), file("in/b", HELLO)];
        let mut seen = vec![];
        let got = models.fetch(&from, &right, Some("many"), |it| seen.push(it));
        got.await.unwrap();
        assert_eq!(seen, [50, 100]);
        assert!(app.join("speech/many/in/b").exists());
        assert_eq!(*asked.lock().unwrap(), ["/a", "/in/b", "/in/b"]);
    }

    #[test]
    fn half_a_model_of_many_files_goes_and_a_whole_one_stays() {
        let app = meh_testing::TestDir::new();
        let models = Models::new(&app);
        let neural = Listener::NemotronNeural;
        let put = |without: usize| {
            for (place, bytes) in models.files(neural).skip(without) {
                std::fs::create_dir_all(place.parent().unwrap()).unwrap();
                let file = std::fs::File::create(place).unwrap();
                file.set_len(bytes).unwrap();
            }
        };
        put(1);
        assert!(!models.has(neural));
        models.drop_half(neural).unwrap();
        assert!(!models.path(neural).exists());
        put(0);
        models.drop_half(neural).unwrap();
        assert!(models.has(neural));
        models.remove_unused(None).unwrap();
        assert!(!models.path(neural).exists());
    }
}
