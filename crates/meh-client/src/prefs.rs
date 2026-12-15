//! What this app keeps for itself: which gateway it's paired with, how it looks, and
//! where you left off (NV1, GW27). Never anything secret, except the device's key,
//! which has its own file.

use crate::wsl::InWsl;
use meh_link::{client::Paired, keys::DeviceKey};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    profile::Model,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    #[default]
    System,
    Dark,
    Light,
}

/// How much moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Motion {
    #[default]
    System,
    Less,
}

/// Which alerts this app shows. Each app has its own choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notify {
    pub needs_you: bool,
    pub failed: bool,
    pub finished: bool,
}

impl Default for Notify {
    fn default() -> Self {
        Self {
            needs_you: true,
            failed: true,
            finished: false,
        }
    }
}

/// How a window was left.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Window {
    pub sidebar_hidden: bool,
    /// The side panel's open tool.
    pub panel: Option<String>,
    pub panel_width: Option<f32>,
    /// Position and size.
    pub bounds: Option<[f32; 4]>,
}

/// Where you were in a conversation, as its page names it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub key: String,
    pub offset: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub device: Option<DeviceId>,
    pub paired: Option<Paired>,
    /// Where that gateway is, if this app set it up in WSL.
    pub wsl: Option<InWsl>,
    pub look: Look,
    pub motion: Motion,
    /// What the system asks for, as the conversation page last found it. Remembered,
    /// because the app starts before the page does.
    pub system_less_motion: bool,
    pub notify: Notify,
    pub window: Window,
    pub thread: Option<ThreadId>,
    /// Only threads you scrolled up in.
    pub places: BTreeMap<ThreadId, Place>,
    /// Not sent yet. A new thread's draft belongs to its project.
    pub drafts: BTreeMap<String, String>,
    /// The computer you last started a thread on, for each project (NT2).
    pub last_worker: BTreeMap<ProjectId, DeviceId>,
    pub last_project: Option<ProjectId>,
    /// The day whose archiving note was dismissed.
    pub seen_note: Option<String>,
    /// Computers whose link this app carries over SSH (GW22).
    pub tunnels: Vec<String>,
    /// As each profile's agent last described them, so they have names before it's asked.
    pub models: BTreeMap<ProfileId, Vec<Model>>,
}

/// Where one app keeps its files.
#[derive(Clone, Debug)]
pub struct Folder(pub PathBuf);

impl Folder {
    /// `~/.meh/app`, or `MEH_APP_HOME`.
    pub fn usual() -> Self {
        let home = std::env::home_dir().unwrap_or_default();
        Self(std::env::var_os("MEH_APP_HOME").map_or_else(|| home.join(".meh/app"), PathBuf::from))
    }

    fn file(&self) -> PathBuf {
        self.0.join("app.json")
    }

    pub fn load(&self) -> io::Result<Prefs> {
        let mut prefs: Prefs = match std::fs::read(self.file()) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{}: {error}", self.file().display()),
                )
            })?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Prefs::default(),
            Err(error) => return Err(error),
        };
        if prefs.device.is_none() {
            prefs.device = Some(DeviceId::new(crate::now_ms()));
            self.save(&prefs)?;
        }
        Ok(prefs)
    }

    pub fn save(&self, prefs: &Prefs) -> io::Result<()> {
        std::fs::create_dir_all(&self.0)?;
        replace(&self.file(), &serde_json::to_vec_pretty(prefs)?)
    }

    pub fn key(&self) -> io::Result<DeviceKey> {
        std::fs::create_dir_all(&self.0)?;
        DeviceKey::load_or_create(&self.0.join("device.key"))
    }

    /// Become somebody new, to pair with a gateway as.
    pub fn renew(&self, prefs: &mut Prefs) -> io::Result<(DeviceId, DeviceKey)> {
        let device = DeviceId::new(crate::now_ms());
        prefs.device = Some(device);
        self.save(prefs)?;
        Ok((device, DeviceKey::renew(&self.0.join("device.key"))?))
    }
}

/// All of it or none of it, so a crash can't leave half a file.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    std::fs::write(&new, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(new, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> Folder {
        let name = format!("meh-prefs-{}", DeviceId::new(crate::now_ms()));
        Folder(std::env::temp_dir().join(name))
    }

    #[test]
    fn an_app_is_the_same_device_after_a_restart() {
        let folder = folder();
        let first = folder.load().unwrap();
        let mut prefs = first.clone();
        prefs.drafts.insert("x".into(), "not sent".into());
        prefs.look = Look::Light;
        folder.save(&prefs).unwrap();
        assert_eq!(folder.load().unwrap(), prefs);
        assert_eq!(prefs.device, first.device);
        assert_eq!(
            folder.key().unwrap().public(),
            folder.key().unwrap().public()
        );
        std::fs::remove_dir_all(folder.0).unwrap();
    }

    #[test]
    fn files_from_other_versions_still_load() {
        let folder = folder();
        std::fs::create_dir_all(&folder.0).unwrap();
        std::fs::write(folder.file(), r#"{"look":"dark","something_new":1}"#).unwrap();
        assert_eq!(folder.load().unwrap().look, Look::Dark);
        std::fs::write(folder.file(), "not json").unwrap();
        assert!(
            folder.load().is_err(),
            "a damaged file is never quietly replaced"
        );
        std::fs::remove_dir_all(folder.0).unwrap();
    }
}
