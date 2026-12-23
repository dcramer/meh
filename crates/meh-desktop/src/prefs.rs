use crate::{
    placement::Placement,
    wsl::{Awake, InWsl},
};
use meh_client::{drafts::Of, look::Theme, said::Place, speech::Listener, tabs::Tabs};
use meh_link::{
    client::Paired,
    keys::{DeviceKey, replace_private},
    release::Channel,
    shared::{Diagnostics, Where},
};
use meh_proto::{
    id::{DeviceId, ProjectId, ThreadId},
    readable,
};
use meh_telemetry::Uuid;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::PathBuf,
};

const MOST_NOTES: usize = 50;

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
    #[serde(skip_serializing)]
    look: Option<String>,
    pub zoom: Option<u16>,
    pub system_less_motion: bool,
    pub finishes_quietly: bool,
    pub window: Window,
    pub thread: Option<ThreadId>,
    pub places: BTreeMap<ThreadId, Place>,
    pub tabs: BTreeMap<ThreadId, Tabs>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub notes: BTreeMap<ThreadId, String>,
    #[serde(rename = "drafts", skip_serializing_if = "BTreeMap::is_empty")]
    before_drafts: BTreeMap<String, String>,
    pub last_place: BTreeMap<ProjectId, Where>,
    pub last_project: Option<ProjectId>,
    pub welcomed: bool,
    pub quits_with_window: bool,
    pub knows_tray: bool,
    pub knows_chatgpt_pays: bool,
    pub diagnostics: Diagnostics,
    pub install: Option<Uuid>,
    pub no_updates: bool,
    #[serde(deserialize_with = "readable::if_known")]
    pub channel: Option<Channel>,
    pub speech: Option<Listener>,
}

impl Prefs {
    pub fn keeps_note(&mut self, thread: ThreadId, text: &str) {
        self.notes.remove(&thread);
        if text.trim().is_empty() {
            return;
        }
        while self.notes.len() >= MOST_NOTES {
            self.notes.pop_first();
        }
        self.notes.insert(thread, text.to_owned());
    }

    fn choose_the_theme_of_before(&mut self) {
        let before = match self.look.take().as_deref() {
            Some("dark") => Theme::MehDark,
            Some("light") => Theme::MehLight,
            _ => return,
        };
        self.theme.get_or_insert(before);
    }

    pub fn older_drafts(&self) -> Vec<(Of, String)> {
        let of = |key: &str| match key.starts_with("new:") {
            true => Some(Of::New),
            false => Of::keyed(key),
        };
        let all = self.before_drafts.iter();
        all.filter_map(|(key, text)| Some((of(key)?, text.clone())))
            .collect()
    }

    pub fn forgets_older_drafts(&mut self) {
        self.before_drafts.clear();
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
    use serde_json::json;

    fn folder() -> meh_testing::Within<Folder> {
        meh_testing::Folder::new().holds(Folder)
    }

    #[test]
    fn an_app_is_the_same_device_after_a_restart() {
        let folder = folder();
        let first = folder.load().unwrap();
        let mut prefs = first.clone();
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
    fn a_note_you_didnt_send_is_kept_and_only_so_many_are() {
        let (mut prefs, thread) = (Prefs::default(), ThreadId::made_at(1));
        prefs.keeps_note(thread, "Make it blue");
        assert_eq!(prefs.notes[&thread], "Make it blue");
        prefs.keeps_note(thread, " ");
        assert!(prefs.notes.is_empty());
        prefs.keeps_note(thread, "The oldest");
        for at in 0..MOST_NOTES as u64 {
            prefs.keeps_note(ThreadId::made_at(2 + at), "a");
        }
        assert_eq!(prefs.notes.len(), MOST_NOTES);
        assert!(!prefs.notes.contains_key(&thread));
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
    fn an_older_apps_drafts_are_there_until_they_moved() {
        let folder = folder();
        std::fs::create_dir_all(&folder.0).unwrap();
        let thread = ThreadId::made_at(1);
        let old = json!({"drafts": {"new:1": "Fix it", "new": "Then ship", thread.to_string(): "A reply", "x": "?"}});
        std::fs::write(folder.file(), old.to_string()).unwrap();
        let mut prefs = folder.load().unwrap();
        let mut drafts = prefs.older_drafts();
        drafts.sort();
        let new = |text: &str| (Of::New, text.to_owned());
        let reply = (Of::Thread(thread), "A reply".to_owned());
        assert_eq!(drafts, [new("Fix it"), new("Then ship"), reply]);
        folder.save(&prefs).unwrap();
        assert_eq!(folder.load().unwrap(), prefs);
        prefs.forgets_older_drafts();
        folder.save(&prefs).unwrap();
        assert_eq!(folder.load().unwrap().older_drafts(), []);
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
