use crate::home::Home;
use meh_link::shared::{Diagnostics, State};
use meh_telemetry::Uuid;
use serde::{Deserialize, Serialize};
use std::{io, path::PathBuf};

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(flatten)]
    setting: Diagnostics,
    #[serde(default)]
    install: Option<Uuid>,
}

fn file(home: &Home) -> PathBuf {
    home.0.join("diagnostics.json")
}

fn load(home: &Home) -> Saved {
    let saved = std::fs::read(file(home)).ok();
    let saved = saved.and_then(|text| serde_json::from_slice(&text).ok());
    saved.unwrap_or_default()
}

pub fn resume(home: &Home) {
    let saved = load(home);
    saved.setting.apply(saved.install);
}

pub fn save(home: &Home, state: &State) -> io::Result<()> {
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
        let folder = std::env::temp_dir().join(format!("meh-saved-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&folder).unwrap();
        let home = Home(folder.clone());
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
        std::fs::remove_dir_all(folder).unwrap();
    }
}
