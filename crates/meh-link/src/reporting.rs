use crate::{
    keys::remove,
    shared::{Diagnostics, State},
};
use meh_telemetry::Uuid;
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(flatten)]
    setting: Diagnostics,
    #[serde(default)]
    install: Option<Uuid>,
}

fn file(home: &Path) -> PathBuf {
    home.join("diagnostics.json")
}

fn load(home: &Path) -> Saved {
    let saved = std::fs::read(file(home)).ok();
    let saved = saved.and_then(|text| serde_json::from_slice(&text).ok());
    saved.unwrap_or_default()
}

pub fn setting(home: &Path) -> meh_telemetry::Setting {
    let saved = load(home);
    meh_telemetry::Setting {
        share: saved.setting.is_on(),
        install: saved.install,
    }
}

pub fn resume(home: &Path) {
    meh_telemetry::follow(&setting(home));
}

pub fn forget(home: &Path) -> io::Result<()> {
    Diagnostics::default().apply(None);
    remove(&file(home))
}

pub fn save(home: &Path, state: &State) -> io::Result<()> {
    let saved = Saved {
        setting: state.diagnostics.clone(),
        install: state.install,
    };
    std::fs::write(file(home), serde_json::to_vec(&saved)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_knows_its_install_before_it_finds_the_gateway() {
        let home = meh_testing::TestDir::new();
        std::fs::write(file(&home), r#"{"share":true,"dsn":null,"full":false}"#).unwrap();
        let before = load(&home);
        assert!(before.setting.is_on() && before.install.is_none());

        let state = State {
            diagnostics: before.setting,
            install: Some(Uuid::new_v4()),
            ..State::default()
        };
        save(&home, &state).unwrap();
        let after = load(&home);
        assert_eq!(after.install, state.install);
        assert!(after.setting.is_on());

        forget(&home).unwrap();
        forget(&home).unwrap();
        let forgotten = load(&home);
        assert!(!forgotten.setting.is_on() && forgotten.install.is_none());
    }
}
