mod written;

pub use written::Written;

use meh_link::{
    large::{Large, part_of},
    release::FetchError,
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
}

impl Listener {
    pub const ALL: [Self; 2] = [Self::ParakeetUltra, Self::NemotronUnified];

    pub fn name(self) -> &'static str {
        match self {
            Self::ParakeetUltra => "Parakeet Ultra",
            Self::NemotronUnified => "Nemotron Unified",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Self::ParakeetUltra => "Writes when you stop. The most accurate.",
            Self::NemotronUnified => "Writes while you talk. Best at English.",
        }
    }

    fn model(self) -> Large<'static> {
        match self {
            Self::ParakeetUltra => Large {
                url: "https://huggingface.co/handy-computer/parakeet-ultra-gguf/resolve/a1539be1b849ea7463b88343e5277b373d0c4ea9/parakeet-ultra-Q4_K_M.gguf",
                sum: "c69b7a5f9071a7afd8a1818ef7ae542c386c4b01ed0cac380c19a99947646bf9",
                bytes: 486_280_096,
            },
            Self::NemotronUnified => Large {
                url: "https://huggingface.co/handy-computer/nemotron-labs-unified-asr-0.6b-gguf/resolve/b4e9896606dea32ab54d35ad8751e54864fb1af2/nemotron-labs-unified-asr-0.6b-Q4_K_M.gguf",
                sum: "60135c7fea8cfcce6df60da3edfc2de7cd372238b6dc32f8308d1e1b78eb3e21",
                bytes: 485_229_440,
            },
        }
    }

    pub fn bytes(self) -> u64 {
        self.model().bytes
    }

    fn file(self) -> &'static str {
        let url = self.model().url;
        url.rsplit_once('/').map_or(url, |(_, file)| file)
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
        self.folder.join(listener.file())
    }

    pub fn has(&self, listener: Listener) -> bool {
        let found = std::fs::metadata(self.path(listener));
        found.is_ok_and(|found| found.len() == listener.bytes())
    }

    pub async fn download(
        &self,
        listener: Listener,
        mut tells: impl FnMut(u8),
    ) -> Result<(), FetchError> {
        tokio::fs::create_dir_all(&self.folder).await?;
        let model = listener.model();
        let mirrored = self
            .from
            .as_ref()
            .map(|from| format!("{from}/{}", listener.file()));
        let url = mirrored.as_deref().unwrap_or(model.url);
        let mut last = None;
        Large { url, ..model }
            .fetch(&self.path(listener), |has| {
                let percent = (has * 100 / listener.bytes()) as u8;
                if last.replace(percent) != Some(percent) {
                    tells(percent);
                }
            })
            .await
    }

    pub fn remove_unused(&self, wanted: Option<Listener>) -> io::Result<()> {
        let mut unused = Listener::ALL.to_vec();
        unused.retain(|listener| Some(*listener) != wanted);
        for listener in unused {
            self.drop_half(listener)?;
            remove(&self.path(listener))?;
        }
        Ok(())
    }

    pub fn has_half(&self, listener: Listener) -> bool {
        part_of(&self.path(listener)).exists()
    }

    pub fn drop_half(&self, listener: Listener) -> io::Result<()> {
        remove(&part_of(&self.path(listener)))
    }
}

fn remove(file: &Path) -> io::Result<()> {
    match std::fs::remove_file(file) {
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
        let app = meh_testing::Folder::new();
        let models = Models::new(&app);
        models.remove_unused(None).unwrap();
        let paths = Listener::ALL.map(|listener| models.path(listener));
        std::fs::create_dir_all(paths[0].parent().unwrap()).unwrap();
        for path in &paths {
            std::fs::write(part_of(path), "half").unwrap();
            let whole = std::fs::File::create(path).unwrap();
            whole.set_len(Listener::ALL[0].bytes()).unwrap();
        }
        assert!(models.has(Listener::ALL[0]));
        assert!(!models.has(Listener::ALL[1]), "it isn't the right size");
        models.remove_unused(Some(Listener::ALL[0])).unwrap();
        assert!(paths[0].exists() && part_of(&paths[0]).exists());
        assert!(!paths[1].exists() && !part_of(&paths[1]).exists());
        models.remove_unused(None).unwrap();
        assert!(!paths[0].exists() && !part_of(&paths[0]).exists());
    }
}
