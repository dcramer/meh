use meh_client::drafts::Of;
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct OlderDrafts {
    typed: BTreeMap<String, String>,
}

pub fn file(home: &Path) -> PathBuf {
    home.join("drafts.json")
}

impl OlderDrafts {
    pub fn load(file: &Path) -> io::Result<Self> {
        match std::fs::read(file) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    pub fn typed(self) -> Vec<(Of, String)> {
        let all = self.typed.into_iter();
        all.filter_map(|(key, text)| Some((Of::keyed(&key)?, text)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_file_starts_empty_rather_than_failing() {
        let home = meh_testing::TestDir::new();
        let path = file(&home);
        std::fs::write(&path, "{not json").unwrap();
        assert_eq!(OlderDrafts::load(&path).unwrap(), OlderDrafts::default());
    }
}
