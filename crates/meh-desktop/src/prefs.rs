use crate::{
    placement::Placement,
    wsl::{Awake, InWsl},
};
use meh_client::{drafts::Of, speech::Listener, tabs::Tabs, theme::Theme, webview_inbound::Place};
use meh_link::{
    client::Paired,
    keys::{DeviceKey, replace_private},
    legacy_chats::as_project,
    release::Channel,
    shared::{Diagnostics, Where},
};
use meh_proto::{
    compat_serde,
    id::{DeviceId, ProjectId, ThreadId},
    thread::ThreadTarget,
};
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
    pub overview_hidden: bool,
    pub composer_folded: bool,
    #[serde(rename = "panel_open")]
    pub was_panel_open: bool,
    pub panel_width: Option<f32>,
    pub split_ratio: Option<f32>,
    pub details_open: bool,
    pub folded: BTreeSet<ProjectId>,
    pub folded_groups: BTreeSet<String>,
    pub other_threads_open: bool,
    pub bounds: Option<[f32; 4]>,
    pub maximized: bool,
    pub placement: Option<Placement>,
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
    pub zoom: Option<u16>,
    pub system_less_motion: bool,
    pub finishes_quietly: bool,
    #[serde(rename = "space_transcript")]
    pub shows_transcript: bool,
    pub window: Window,
    pub thread: Option<ThreadId>,
    pub was_over: bool,
    pub used_ms: Option<u64>,
    pub places: BTreeMap<ThreadId, Place>,
    pub tabs: BTreeMap<ThreadId, Tabs>,
    #[serde(rename = "drafts", skip_serializing_if = "BTreeMap::is_empty")]
    before_drafts: BTreeMap<String, String>,
    pub last_place: BTreeMap<ProjectId, Where>,
    pub last_project: Option<ProjectId>,
    pub welcomed: bool,
    pub quits_with_window: bool,
    pub knows_tray: bool,
    pub knows_chatgpt_pays: bool,
    pub diagnostics: Diagnostics,
    pub no_basic_telemetry: bool,
    pub install: Option<Uuid>,
    pub no_updates: bool,
    #[serde(deserialize_with = "compat_serde::if_known")]
    pub channel: Option<Channel>,
    pub speech: Option<Listener>,
}

impl Prefs {
    pub fn last_place_of(&self, target: impl Into<ThreadTarget>) -> Option<&Where> {
        self.last_place.get(&as_project(target.into()).project()?)
    }

    pub fn remember_place(&mut self, target: ThreadTarget, place: Where) {
        if let Some(id) = as_project(target).project() {
            self.last_place.insert(id, place);
        }
    }

    pub fn older_drafts(&self) -> Vec<(Of, String)> {
        let all = self.before_drafts.iter();
        all.filter_map(|(key, text)| Some((Of::keyed(key)?, text.clone())))
            .collect()
    }

    pub fn forgets_older_drafts(&mut self) {
        self.before_drafts.clear();
    }

    pub fn forget_gateway(&mut self) {
        self.wsl = None;
        self.awake.clear();
        self.window.folded.clear();
        self.window.folded_groups.clear();
        self.window.other_threads_open = false;
        self.thread = None;
        self.was_over = false;
        self.used_ms = None;
        self.places.clear();
        self.tabs.clear();
        self.before_drafts.clear();
        self.last_place.clear();
        self.last_project = None;
        self.diagnostics = Diagnostics::default();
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
        match std::fs::read(self.file()) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{}: {error}", self.file().display()),
                )
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Prefs::default()),
            Err(error) => Err(error),
        }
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
    use serde_json::json;

    fn folder() -> meh_testing::Scoped<Folder> {
        meh_testing::TestDir::new().holds(Folder)
    }

    #[test]
    fn a_view_chosen_when_only_spaces_had_one_still_counts() {
        let prefs: Prefs = serde_json::from_value(json!({"space_transcript": true})).unwrap();
        assert!(prefs.shows_transcript);
        assert_eq!(json!(prefs)["space_transcript"], true);
        assert!(!Prefs::default().shows_transcript);
    }

    #[test]
    fn an_app_is_the_same_device_after_a_restart() {
        let folder = folder();
        let mut prefs = folder.load().unwrap();
        prefs.device = Some(DeviceId::made_at(1));
        prefs.theme = Some(Theme::Dracula);
        folder.save(&prefs).unwrap();
        assert_eq!(folder.load().unwrap(), prefs);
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
    }

    #[test]
    fn an_older_apps_drafts_are_there_until_they_moved() {
        let folder = folder();
        let thread = ThreadId::made_at(1);
        let old = json!({"drafts": {"new": "Then ship", thread.to_string(): "A reply", "x": "?"}});
        std::fs::write(folder.file(), old.to_string()).unwrap();
        let mut prefs = folder.load().unwrap();
        let mut drafts = prefs.older_drafts();
        drafts.sort();
        let new = (Of::New, "Then ship".to_owned());
        let reply = (Of::Thread(thread), "A reply".to_owned());
        assert_eq!(drafts, [new, reply]);
        folder.save(&prefs).unwrap();
        assert_eq!(folder.load().unwrap(), prefs);
        prefs.forgets_older_drafts();
        folder.save(&prefs).unwrap();
        assert_eq!(folder.load().unwrap().older_drafts(), []);
    }

    #[test]
    fn files_from_other_versions_still_load() {
        let folder = folder();
        std::fs::write(folder.file(), r#"{"theme":"nord","something_new":1}"#).unwrap();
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
