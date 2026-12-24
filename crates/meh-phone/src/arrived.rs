use meh_client::tabs::{Key, Tab, Tabs};
use meh_link::{api::OnScreen, keys::replace_private};
use meh_proto::{
    id::ThreadId,
    thing::{Kind, Thing},
    thread::Summary,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use url::{Host, Url};

const MOST_THREADS: usize = 200;
const MOST_NEW: usize = 50;

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Met {
    opened_ms: u64,
    tabs: Tabs,
}

#[derive(Default)]
pub struct Arrived {
    file: Option<PathBuf>,
    threads: BTreeMap<ThreadId, Met>,
}

pub fn file(home: &Path) -> PathBuf {
    home.join("arrived.json")
}

pub fn is_only_for_a_computer(thing: &Thing) -> bool {
    thing.kind == Kind::Page && thing.url.as_deref().is_some_and(is_local)
}

fn is_local(url: &str) -> bool {
    let url = Url::parse(url).ok();
    match url.as_ref().and_then(Url::host) {
        Some(Host::Domain(name)) => name.trim_end_matches('.') == "localhost",
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unspecified(),
        None => false,
    }
}

fn is_the_same(one: &Key, other: &Key) -> bool {
    match (one, other) {
        (Key::Page(one), Key::Page(other)) => {
            one == other || Url::parse(one).is_ok_and(|one| Url::parse(other) == Ok(one))
        }
        _ => one == other,
    }
}

impl Arrived {
    pub fn load(file: PathBuf) -> Self {
        let kept = std::fs::read(&file).ok();
        let kept = kept.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        Self {
            file: Some(file),
            threads: kept.unwrap_or_default(),
        }
    }

    pub fn forget(&mut self) {
        if let Some(file) = &self.file {
            let _ = std::fs::remove_file(file);
        }
        self.threads.clear();
    }

    pub fn keeps_only(&mut self, is_there: impl Fn(ThreadId) -> bool) {
        let had = self.threads.len();
        self.threads.retain(|thread, _| is_there(*thread));
        if self.threads.len() < had {
            self.save();
        }
    }

    fn change(&mut self, thread: ThreadId, change: impl FnOnce(&mut Met)) {
        let Some(met) = self.threads.get_mut(&thread) else {
            return;
        };
        let had = met.clone();
        change(met);
        met.tabs.open.retain(|tab| match &tab.key {
            Key::Page(url) => !is_local(url),
            _ => true,
        });
        let too_many = met.tabs.open.len().saturating_sub(MOST_NEW);
        met.tabs.open.drain(..too_many);
        if *met != had {
            self.save();
        }
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        let kept = serde_json::to_vec(&self.threads).map_err(std::io::Error::other);
        if let Err(error) = kept.and_then(|kept| replace_private(file, &kept)) {
            meh_telemetry::report!(error, "couldn't keep what's new in the panel");
        }
    }

    pub fn opens(&mut self, thread: ThreadId, summary: &Summary, now_ms: u64) {
        if self.threads.contains_key(&thread) {
            return;
        }
        let was_read = summary.unread.is_none();
        let looked = summary.last_shown.filter(|_| was_read).unwrap_or_default();
        let met = Met {
            opened_ms: now_ms,
            tabs: Tabs::since(looked),
        };
        self.threads.insert(thread, met);
        while self.threads.len() > MOST_THREADS {
            let oldest = self.threads.iter().min_by_key(|(_, met)| met.opened_ms);
            let Some(oldest) = oldest.map(|(thread, _)| *thread) else {
                break;
            };
            self.threads.remove(&oldest);
        }
        self.save();
    }

    pub fn looked(&self, thread: ThreadId) -> Option<u64> {
        self.threads.get(&thread).map(|met| met.tabs.looked())
    }

    pub fn shows(&mut self, thread: ThreadId, newest_first: &[Thing]) {
        self.change(thread, |met| drop(met.tabs.arrive(newest_first, false)));
    }

    pub fn has_open(&mut self, thread: ThreadId, screens: &[OnScreen]) {
        self.change(thread, |met| {
            for closed in met.tabs.shows(screens) {
                met.tabs.shut(&closed);
            }
        });
    }

    pub fn is_opened(&mut self, thread: ThreadId, key: &Key) {
        self.change(thread, |met| {
            met.tabs.open.retain(|tab| !is_the_same(&tab.key, key));
        });
    }

    pub fn new_in(&self, thread: ThreadId) -> &[Tab] {
        self.threads.get(&thread).map_or(&[], |met| &met.tabs.open)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::content::{Block, Data, Looks};
    use serde_json::json;

    fn thread() -> ThreadId {
        let its = "0000000001YERSQN9J25A00JE5";
        its.parse().expect("an ID")
    }

    fn summary(last_shown: Option<u64>, unread: Option<u64>) -> Summary {
        let its = json!({
            "seq": 9, "title": "Fix the login", "profile": meh_proto::id::ProfileId::made_at(1),
            "choice": {"model": "opus", "effort": null}, "parent": null, "running": false,
            "question": null, "waiting_since_ms": null, "paused_until_ms": null,
            "auto_resume": false, "failed": false, "pr": null,
            "usage": meh_proto::event::Usage::default(), "last_active_ms": 0,
            "last_shown": last_shown, "unread": unread,
        });
        serde_json::from_value(its).expect("a summary")
    }

    fn drawing(seq: u64) -> Thing {
        let block = Block::Resource {
            uri: format!("meh://shown/{seq}"),
            mime: "text/html".to_owned(),
            data: Data::Text(String::new()),
            looks: Looks::default(),
            card: None,
        };
        Thing::shown(meh_proto::thing::At { seq, index: 0 }, 0, &block)
    }

    fn page(seq: u64, url: &str) -> Thing {
        let block = Block::ResourceLink {
            uri: url.to_owned(),
            name: String::new(),
            mime: None,
            bytes: None,
        };
        Thing::shown(meh_proto::thing::At { seq, index: 0 }, 0, &block)
    }

    fn screen(id: &str) -> OnScreen {
        OnScreen {
            by: "browser".to_owned(),
            id: id.to_owned(),
            title: id.to_owned(),
            ..OnScreen::default()
        }
    }

    fn names(arrived: &Arrived) -> Vec<&str> {
        let all = arrived.new_in(thread()).iter();
        all.map(|tab| tab.name.as_str()).collect()
    }

    #[test]
    fn whats_new_stays_new_until_its_opened_also_after_a_restart() {
        let home = meh_testing::Folder::new();
        let mut arrived = Arrived::load(file(&home));
        arrived.opens(thread(), &summary(Some(3), None), 1);
        arrived.shows(thread(), &[drawing(3), drawing(2)]);
        assert_eq!(names(&arrived), [""; 0], "a thread you've read has no news");
        arrived.shows(thread(), &[drawing(5), drawing(3)]);
        arrived.has_open(thread(), &[screen("a")]);
        assert_eq!(names(&arrived), ["5", "a"]);

        let mut arrived = Arrived::load(file(&home));
        arrived.opens(thread(), &summary(Some(5), None), 2);
        assert_eq!(names(&arrived), ["5", "a"]);
        arrived.is_opened(thread(), &Tab::thing(&drawing(5)).key);
        arrived.shows(thread(), &[drawing(5), drawing(3)]);
        arrived.has_open(thread(), &[screen("a")]);
        assert_eq!(names(&arrived), ["a"]);
        arrived.has_open(thread(), &[]);
        assert_eq!(names(&arrived), [""; 0], "it closed");
        arrived.forget();
        assert!(!file(&home).exists());
    }

    #[test]
    fn an_unread_thread_has_news_when_its_first_opened() {
        let mut arrived = Arrived::default();
        arrived.opens(thread(), &summary(Some(3), Some(4)), 1);
        arrived.shows(thread(), &[drawing(3)]);
        assert_eq!(names(&arrived), ["3"]);
    }

    #[test]
    fn a_page_on_localhost_is_no_news_on_a_phone() {
        let mut arrived = Arrived::default();
        arrived.opens(thread(), &summary(None, None), 1);
        let pages = [
            page(5, "http://localhost:5173/"),
            page(4, "https://acme.dev"),
        ];
        arrived.shows(thread(), &pages);
        assert_eq!(names(&arrived), ["acme.dev"]);
        assert_eq!(arrived.looked(thread()), Some(5));
        arrived.is_opened(thread(), &Key::Page("https://ACME.dev/".to_owned()));
        assert_eq!(names(&arrived), [""; 0], "it's the same page");

        for (url, is_local) in [
            ("https://localhost:5173/", true),
            ("http://LOCALHOST:5173/", true),
            ("HTTP://localhost", true),
            ("https://127.0.0.1/", true),
            ("http://0.0.0.0:80/", true),
            ("https://[::1]:8443/a", true),
            ("https://localhost.evil.dev/", false),
            ("https://acme.dev/?to=localhost", false),
            ("localhost", false),
        ] {
            assert_eq!(is_only_for_a_computer(&page(1, url)), is_local, "{url}");
        }
    }

    #[test]
    fn a_deleted_thread_leaves_nothing_of_its_own() {
        let home = meh_testing::Folder::new();
        let mut arrived = Arrived::load(file(&home));
        let other = ThreadId::made_at(7);
        for thread in [thread(), other] {
            arrived.opens(thread, &summary(None, None), 1);
            arrived.shows(thread, &[drawing(2)]);
        }
        arrived.keeps_only(|its| its == other);
        let arrived = Arrived::load(file(&home));
        assert_eq!(arrived.looked(thread()), None);
        assert_eq!(arrived.new_in(other).len(), 1);
    }

    #[test]
    fn it_keeps_so_many_threads_and_so_many_new_things() {
        let mut arrived = Arrived::default();
        arrived.opens(thread(), &summary(None, None), 0);
        for at in 1..=MOST_THREADS as u64 {
            arrived.opens(ThreadId::made_at(at), &summary(None, None), at);
        }
        assert_eq!(arrived.threads.len(), MOST_THREADS);
        assert_eq!(arrived.looked(thread()), None, "the oldest went");
        arrived.opens(thread(), &summary(None, None), 1_000);
        for seq in 1..=MOST_NEW as u64 + 9 {
            arrived.shows(thread(), &[drawing(seq)]);
        }
        assert_eq!(arrived.new_in(thread()).len(), MOST_NEW);
    }
}
