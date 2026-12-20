use crate::wsl::{Awake, InWsl};
use meh_client::{compose::NEW, look::Theme, said::Place, speech::Listener, tabs::Tabs};
use meh_link::{
    client::Paired,
    keys::{DeviceKey, replace_private},
    shared::{Diagnostics, Where},
};
use meh_proto::id::{DeviceId, ProjectId, ThreadId};
use meh_telemetry::Uuid;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::PathBuf,
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Window {
    pub sidebar_hidden: bool,
    pub sidebar_width: Option<f32>,
    pub panel_open: bool,
    pub panel_width: Option<f32>,
    pub details_open: bool,
    pub folded: BTreeSet<ProjectId>,
    pub folded_threads: BTreeSet<ThreadId>,
    pub bounds: Option<[f32; 4]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tunnel {
    pub host: String,
    pub gateway: DeviceId,
    pub name: String,
    pub address: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub device: Option<DeviceId>,
    pub paired: Option<Paired>,
    pub wsl: Option<InWsl>,
    pub awake: Vec<Awake>,
    #[serde(deserialize_with = "Theme::if_known")]
    pub theme: Option<Theme>,
    #[serde(skip_serializing)]
    look: Option<String>,
    pub zoom: Option<u16>,
    pub system_less_motion: bool,
    pub finishes_quietly: bool,
    pub window: Window,
    pub thread: Option<ThreadId>,
    pub places: BTreeMap<ThreadId, Place>,
    pub tabs: BTreeMap<ThreadId, Tabs>,
    pub drafts: BTreeMap<String, String>,
    pub last_place: BTreeMap<ProjectId, Where>,
    pub last_project: Option<ProjectId>,
    pub welcomed: bool,
    pub quits_with_window: bool,
    pub knows_tray: bool,
    pub knows_chatgpt_pays: bool,
    pub tunnels: Vec<String>,
    pub other_tunnels: Vec<Tunnel>,
    pub diagnostics: Diagnostics,
    pub install: Option<Uuid>,
    pub no_updates: bool,
    pub speech: Option<Listener>,
}

impl Prefs {
    pub fn carry(&mut self, host: &str) {
        self.other_tunnels.retain(|other| other.host != host);
        if !self.tunnels.iter().any(|known| known == host) {
            self.tunnels.push(host.to_owned());
        }
    }

    pub fn stop_carrying(&mut self, host: &str) {
        self.tunnels.retain(|known| known != host);
        self.other_tunnels.retain(|other| other.host != host);
    }

    pub fn leave_tunnels(&mut self, before: &Paired, address: String, next: DeviceId) {
        if before.gateway == next {
            return;
        }
        let left = std::mem::take(&mut self.tunnels).into_iter();
        self.other_tunnels.extend(left.map(|host| Tunnel {
            host,
            gateway: before.gateway,
            name: before.gateway_name.clone(),
            address: address.clone(),
        }));
        let is_next = |tunnel: &mut Tunnel| tunnel.gateway == next;
        let back = self.other_tunnels.extract_if(.., is_next);
        self.tunnels = back.map(|tunnel| tunnel.host).collect();
    }

    fn choose_the_theme_of_before(&mut self) {
        let before = match self.look.take().as_deref() {
            Some("dark") => Theme::MehDark,
            Some("light") => Theme::MehLight,
            _ => return,
        };
        self.theme.get_or_insert(before);
    }

    fn join_drafts(&mut self) {
        let old: Vec<_> = self
            .drafts
            .keys()
            .filter(|key| key.starts_with("new:"))
            .cloned()
            .collect();
        let old: Vec<_> = old
            .iter()
            .filter_map(|key| self.drafts.remove(key))
            .collect();
        if !old.is_empty() {
            let mut all: Vec<_> = self.drafts.remove(NEW).into_iter().collect();
            all.extend(old);
            self.drafts.insert(NEW.into(), all.join("\n\n"));
        }
    }
}

#[derive(Clone, Debug)]
pub struct Folder(pub PathBuf);

impl Folder {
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
        prefs.join_drafts();
        prefs.choose_the_theme_of_before();
        if prefs.device.is_none() {
            prefs.device = Some(DeviceId::made_at(meh_client::now_ms()));
            self.save(&prefs)?;
        }
        Ok(prefs)
    }

    pub fn save(&self, prefs: &Prefs) -> io::Result<()> {
        std::fs::create_dir_all(&self.0)?;
        replace_private(&self.file(), &serde_json::to_vec_pretty(prefs)?)
    }

    pub fn key(&self) -> io::Result<DeviceKey> {
        std::fs::create_dir_all(&self.0)?;
        DeviceKey::load_or_create(&self.0.join("device.key"))
    }

    pub fn keep_key(&self, key: &DeviceKey) -> io::Result<DeviceKey> {
        std::fs::create_dir_all(&self.0)?;
        key.replace(&self.0.join("device.key"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> meh_testing::Within<Folder> {
        meh_testing::Folder::new().holds(Folder)
    }

    #[test]
    fn an_app_is_the_same_device_after_a_restart() {
        let folder = folder();
        let first = folder.load().unwrap();
        let mut prefs = first.clone();
        prefs.drafts.insert("x".into(), "not sent".into());
        prefs.theme = Some(Theme::Dracula);
        folder.save(&prefs).unwrap();
        assert_eq!(folder.load().unwrap(), prefs);
        assert_eq!(prefs.device, first.device);
        assert_eq!(
            folder.key().unwrap().public(),
            folder.key().unwrap().public()
        );
    }

    #[test]
    fn a_new_key_takes_the_place_of_the_one_before() {
        let folder = folder();
        let new = DeviceKey::generate();
        let kept = folder.keep_key(&new).unwrap();
        assert_eq!(kept.file(), folder.key().unwrap().file());
        assert_eq!(folder.key().unwrap().public(), new.public());
        let newer = DeviceKey::generate();
        let _kept = folder.keep_key(&newer).unwrap();
        assert_eq!(folder.key().unwrap().public(), newer.public());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let file = std::fs::metadata(folder.0.join("device.key")).unwrap();
            assert_eq!(file.permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn drafts_that_belonged_to_projects_become_one() {
        let folder = folder();
        std::fs::create_dir_all(&folder.0).unwrap();
        let old = r#"{"drafts":{"new:1":"Fix it","new:2":"Then ship","7":"A reply"}}"#;
        std::fs::write(folder.file(), old).unwrap();
        let drafts = folder.load().unwrap().drafts;
        assert_eq!(drafts[NEW], "Fix it\n\nThen ship");
        assert_eq!((drafts.len(), drafts["7"].as_str()), (2, "A reply"));
    }

    #[test]
    fn a_tunnel_stays_with_the_gateway_it_was_made_for() {
        let [home, work] = [1, 2].map(DeviceId::made_at);
        let paired = |gateway, name: &str| Paired {
            device: DeviceId::made_at(3),
            gateway,
            gateway_key: DeviceKey::generate().public(),
            gateway_name: name.into(),
            addresses: vec![],
            certificate: meh_link::pairing::Bytes(vec![]),
        };
        let mut prefs = Prefs::default();
        prefs.carry("cloud-01");
        prefs.carry("cloud-01");
        prefs.leave_tunnels(&paired(home, "atlas"), "10.0.0.2:7433".into(), work);
        assert!(prefs.tunnels.is_empty());
        let left = &prefs.other_tunnels[0];
        assert_eq!((left.host.as_str(), left.gateway), ("cloud-01", home));
        assert_eq!(left.address, "10.0.0.2:7433");

        prefs.carry("cloud-02");
        prefs.leave_tunnels(&paired(work, "office"), "10.1.0.2:7433".into(), home);
        assert_eq!(prefs.tunnels, ["cloud-01"]);
        assert_eq!(prefs.other_tunnels[0].host, "cloud-02");
        prefs.leave_tunnels(&paired(home, "atlas"), "10.0.0.3:7433".into(), home);
        assert_eq!(prefs.tunnels, ["cloud-01"], "it's the same gateway");

        prefs.carry("cloud-02");
        assert_eq!(prefs.tunnels, ["cloud-01", "cloud-02"]);
        assert!(prefs.other_tunnels.is_empty(), "it only goes to one");
        prefs.stop_carrying("cloud-01");
        assert_eq!(prefs.tunnels, ["cloud-02"]);
    }

    #[test]
    fn what_finishes_is_heard_even_where_that_was_off_by_default() {
        let folder = folder();
        std::fs::create_dir_all(&folder.0).unwrap();
        std::fs::write(folder.file(), r#"{"notify":{"finished":false}}"#).unwrap();
        assert!(!folder.load().unwrap().finishes_quietly);
    }

    #[test]
    fn files_from_other_versions_still_load() {
        let folder = folder();
        std::fs::create_dir_all(&folder.0).unwrap();
        std::fs::write(folder.file(), r#"{"look":"dark","something_new":1}"#).unwrap();
        assert_eq!(folder.load().unwrap().theme, Some(Theme::MehDark));
        let newer = r#"{"look":"dark","theme":"nord"}"#;
        std::fs::write(folder.file(), newer).unwrap();
        assert_eq!(folder.load().unwrap().theme, Some(Theme::Nord));
        std::fs::write(folder.file(), r#"{"theme":"from_the_future"}"#).unwrap();
        assert_eq!(folder.load().unwrap().theme, None);
        std::fs::write(folder.file(), "not json").unwrap();
        assert!(
            folder.load().is_err(),
            "a damaged file is never quietly replaced"
        );
    }
}
