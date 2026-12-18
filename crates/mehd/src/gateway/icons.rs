mod drawing;
mod page;
mod web;

pub use web::Web;

use super::{
    Core, Gateway, GatewayError, Inner, Result,
    kept::{Held, Kept},
};
use crate::now_ms;
use drawing::Drawn;
use meh_link::{
    api::News,
    icons::{Icon, popular_sites, site_of},
    shared::State,
};
use meh_proto::id::DeviceId;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};
use tokio::sync::Semaphore;
use tracing::Instrument;

const MOST_SITES: usize = 64;
const SITES_AT_ONCE: usize = 6;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const ICON_IS_GOOD_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(10 * 60);
pub(super) const KIND: &str = "icon";

type Known = Held<Option<Drawn>>;

struct Site {
    kept: Kept<Web>,
    not_before_ms: AtomicU64,
}

pub struct Icons {
    web: Web,
    gateway: Weak<Inner>,
    sites: Mutex<BTreeMap<String, Arc<Site>>>,
    at_once: Semaphore,
}

fn after(ms: u64, time: Duration) -> u64 {
    ms.saturating_add(time.as_millis() as u64)
}

impl Site {
    fn is_due(&self, name: &String, now: u64) -> bool {
        let known = self.kept.known(name).filter(|known| known.as_of_ms <= now);
        let good_until = known.map_or(0, |known| {
            let time = known.is.map_or(DAY, |_| ICON_IS_GOOD_FOR);
            after(known.as_of_ms, time)
        });
        let not_before = self.not_before_ms.load(Relaxed);
        let clock_was_ahead = not_before > after(now, DAY);
        now >= good_until && (now >= not_before || clock_was_ahead)
    }

    async fn look(&self, name: &String) {
        let trouble = match self.kept.get(name, Duration::ZERO).await {
            Ok(known) => known.trouble,
            Err(trouble) => Some(trouble.to_string()),
        };
        if trouble == Some(web::REFUSED.to_string()) {
            self.not_before_ms.store(after(now_ms(), DAY), Relaxed);
        }
    }
}

impl Icons {
    pub(super) fn new(web: Web, held: BTreeMap<String, Known>, gateway: &Weak<Inner>) -> Self {
        let icons = Self {
            web,
            gateway: gateway.clone(),
            sites: Mutex::default(),
            at_once: Semaphore::new(SITES_AT_ONCE),
        };
        let all = held.into_iter().map(|(name, known)| {
            let site = icons.site(BTreeMap::from([(name.clone(), known)]));
            (name, site)
        });
        *icons.sites.lock().unwrap() = all.collect();
        icons
    }

    pub fn is_broken(&self) -> bool {
        let sites = self.sites.lock();
        sites.map_or(true, |all| all.values().any(|site| site.kept.is_broken()))
    }

    fn site(&self, held: BTreeMap<String, Known>) -> Arc<Site> {
        let gateway = self.gateway.clone();
        let changed = move |name: &String, held: Option<&Known>| {
            if let Some(gateway) = gateway.upgrade() {
                Gateway(gateway).icon_changed(name, held);
            }
        };
        Arc::new(Site {
            kept: Kept::new(self.web.clone(), held, changed),
            not_before_ms: AtomicU64::default(),
        })
    }

    fn due(&self, names: Vec<String>) -> Vec<(String, Arc<Site>)> {
        if self.web.asks_nobody() {
            return vec![];
        }
        let now = now_ms();
        let mut sites = self.sites.lock().unwrap();
        let mut due = vec![];
        for name in names {
            let site = sites
                .entry(name.clone())
                .or_insert_with(|| self.site(BTreeMap::new()));
            if site.is_due(&name, now) {
                let next = after(now, TRY_AGAIN_AFTER);
                site.not_before_ms.store(next, Relaxed);
                due.push((name, site.clone()));
            }
        }
        due
    }

    fn drawn(&self, name: &String) -> Option<Drawn> {
        let sites = self.sites.lock().unwrap();
        sites.get(name)?.kept.known(name)?.is
    }

    fn drop_all_but(&self, wanted: &BTreeSet<String>) -> Vec<String> {
        let mut sites = self.sites.lock().unwrap();
        let is_unused = |name: &String, site: &mut Arc<Site>| {
            !wanted.contains(name) && Arc::strong_count(site) == 1
        };
        sites
            .extract_if(.., is_unused)
            .map(|(name, _)| name)
            .collect()
    }
}

fn added(state: &State) -> impl Iterator<Item = String> {
    let connectors = state.connectors.values();
    connectors.filter_map(|connector| site_of(&connector.server))
}

fn wanted(state: &State) -> BTreeSet<String> {
    let mut wanted: BTreeSet<_> = popular_sites().map(str::to_owned).collect();
    for site in added(state) {
        if wanted.len() >= MOST_SITES {
            break;
        }
        wanted.insert(site);
    }
    wanted
}

impl Gateway {
    pub(super) fn show_icons(&self, core: &mut Core) {
        let wanted = wanted(&core.index.state);
        for name in self.0.icons.drop_all_but(&wanted) {
            save(core, &name, None);
        }
        let shown = wanted.into_iter().filter_map(|name| {
            let icon = self.0.icons.drawn(&name)?.icon;
            Some((name, icon))
        });
        let icons: BTreeMap<String, Icon> = shown.collect();
        if icons != core.index.icons {
            core.index.icons.clone_from(&icons);
            self.tell(News::Icons { icons });
        }
    }

    fn wants_icon(&self, name: &String) -> bool {
        wanted(&self.core().index.state).contains(name)
    }

    fn icon_changed(&self, name: &String, held: Option<&Known>) {
        let mut core = self.core();
        if wanted(&core.index.state).contains(name) {
            save(&core, name, held);
            self.show_icons(&mut core);
        }
    }

    pub fn look_for_icons(&self, device: DeviceId) -> Result<()> {
        let wanted = {
            let core = self.changing()?;
            core.only_clients(device, "ask for icons")?;
            wanted(&core.index.state)
        };
        self.ask_for_icons(wanted);
        Ok(())
    }

    pub(super) fn look_for_added_icons(&self, core: &Core) {
        let wanted = wanted(&core.index.state);
        let added = added(&core.index.state).filter(|name| wanted.contains(name));
        self.ask_for_icons(added.collect());
    }

    fn ask_for_icons(&self, names: BTreeSet<String>) {
        for (name, site) in self.0.icons.due(names.into_iter().collect()) {
            let gateway = self.clone();
            let asking = async move {
                let place = gateway.0.icons.at_once.acquire().await;
                if gateway.wants_icon(&name) {
                    site.look(&name).await;
                }
                drop((site, place));
                gateway.show_icons(&mut gateway.core());
            };
            tokio::spawn(asking.in_current_span());
        }
    }

    pub fn icon(&self, sum: &str) -> Result<Vec<u8>> {
        let icons = &self.core().index.icons;
        let mut all = icons.iter();
        let found = all.find(|(_, icon)| icon.sum == sum);
        let drawn = found.and_then(|(name, _)| self.0.icons.drawn(name));
        let drawn = drawn.filter(|drawn| drawn.icon.sum == sum);
        let none = || GatewayError::Worker("there's no such icon any more".into());
        Ok(drawn.ok_or_else(none)?.png.0)
    }
}

fn save(core: &Core, name: &String, held: Option<&Known>) {
    if let Err(error) = core.store.keep(KIND, name, held) {
        meh_telemetry::report!(error, "couldn't save an icon");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gateway::{Elsewhere, github::Places, store::Store},
        install::Sources,
    };
    use meh_link::{keys::DeviceKey, pairing::Bytes, shared::Op};
    use meh_proto::id::ConnectorId;
    use serde_json::{from_value, json};
    use std::{net::SocketAddr, path::PathBuf};

    const HOUR_MS: u64 = 60 * 60 * 1000;

    fn drawn() -> Drawn {
        let icon = Icon {
            sum: "abc".into(),
            fades_on_dark: false,
            fades_on_light: false,
        };
        let png = Bytes(vec![1]);
        Drawn { png, icon }
    }

    fn known(is: Option<Drawn>, hours_old: u64) -> Known {
        known_at(is, now_ms() - hours_old * HOUR_MS)
    }

    fn known_at(is: Option<Drawn>, as_of_ms: u64) -> Known {
        from_value(json!({"is": is, "as_of_ms": as_of_ms, "mark": ""})).unwrap()
    }

    fn gone() -> Web {
        let gone = SocketAddr::from(([127, 0, 0, 1], 1));
        Web::pretend(gone, meh_link::tls::internet())
    }

    struct Opened(PathBuf);

    impl Opened {
        fn new() -> Self {
            let name = format!("meh-icons-{}", rand::random::<u64>());
            let folder = std::env::temp_dir().join(name);
            std::fs::create_dir(&folder).unwrap();
            Self(folder)
        }

        fn store(&self) -> Store {
            Store::open(&self.0.join("gateway.db")).unwrap()
        }

        fn kept(&self) -> Vec<String> {
            let kept = self.store().kept::<String, serde_json::Value>(KIND);
            kept.unwrap().into_keys().collect()
        }

        fn gateway(&self) -> Gateway {
            let (own, key) = (DeviceId::made_at(1), DeviceKey::generate());
            let elsewhere = Elsewhere {
                openai: "http://127.0.0.1:1".to_owned(),
                github: Places::usual(),
                agents: Sources::default(),
                icons: gone(),
            };
            Gateway::open_with(&self.0, own, key, "atlas", elsewhere).unwrap()
        }
    }

    impl Drop for Opened {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn an_icon_that_comes_after_its_connector_went_is_not_kept() {
        let folder = Opened::new();
        let gateway = folder.gateway();
        let icon = known(Some(drawn()), 0);
        gateway.icon_changed(&"gone.dev".to_owned(), Some(&icon));
        assert!(folder.kept().is_empty());
        gateway.icon_changed(&"linear.app".to_owned(), Some(&icon));
        assert_eq!(folder.kept(), ["linear.app"]);
    }

    #[tokio::test]
    async fn nothing_stays_of_a_connector_that_went_while_it_was_asked_for() {
        let folder = Opened::new();
        let gateway = folder.gateway();
        gateway.ask_for_icons(["gone.dev".to_owned()].into());
        let is_there = || {
            gateway
                .0
                .icons
                .sites
                .lock()
                .unwrap()
                .contains_key("gone.dev")
        };
        assert!(is_there());
        meh_testing::until(async || is_there(), |is_there| !is_there).await;
    }

    #[tokio::test]
    async fn a_row_that_cannot_be_read_is_dropped_and_the_gateway_opens() {
        let folder = Opened::new();
        let store = folder.store();
        let icon = known(Some(drawn()), 0);
        store.keep(KIND, &"linear.app", Some(&icon)).unwrap();
        store.keep(KIND, &"sentry.io", Some(&"broken")).unwrap();
        drop(store);
        let gateway = folder.gateway();
        assert_eq!(gateway.0.icons.drawn(&"linear.app".into()), Some(drawn()));
        assert_eq!(gateway.0.icons.drawn(&"sentry.io".into()), None);
        assert_eq!(folder.kept(), ["linear.app"]);
    }

    #[test]
    fn a_clock_that_was_ahead_does_not_stop_anything() {
        let icons = icons(vec![
            ("none.dev", known_at(None, now_ms() + 1000 * HOUR_MS)),
            (
                "old.dev",
                known_at(Some(drawn()), now_ms() + 1000 * HOUR_MS),
            ),
        ]);
        let both = ["none.dev", "old.dev"];
        assert_eq!(due(&icons, &both), both);
        assert!(due(&icons, &both).is_empty(), "they're being asked for");
        let site = icons.site(BTreeMap::new());
        let (name, now) = ("none.dev".to_owned(), now_ms());
        site.not_before_ms.store(after(now, DAY), Relaxed);
        assert!(!site.is_due(&name, now));
        site.not_before_ms.store(after(now, DAY * 2), Relaxed);
        assert!(site.is_due(&name, now));
    }

    fn icons(held: Vec<(&str, Known)>) -> Icons {
        let held = held.into_iter();
        let held = held.map(|(name, known)| (name.to_owned(), known));
        Icons::new(gone(), held.collect(), &Weak::new())
    }

    fn due(icons: &Icons, names: &[&str]) -> Vec<String> {
        let names = names.iter().map(ToString::to_string).collect();
        let due = icons.due(names).into_iter();
        due.map(|(name, _)| name).collect()
    }

    #[test]
    fn an_icon_is_good_for_a_month_and_none_for_a_day() {
        let month = 30 * 24;
        let icons = icons(vec![
            ("new.dev", known(Some(drawn()), month - 1)),
            ("old.dev", known(Some(drawn()), month + 1)),
            ("none.dev", known(None, 23)),
            ("long-none.dev", known(None, 25)),
        ]);
        let all = [
            "new.dev",
            "old.dev",
            "none.dev",
            "long-none.dev",
            "never.dev",
        ];
        let first = ["old.dev", "long-none.dev", "never.dev"];
        assert_eq!(due(&icons, &all), first);
        assert!(due(&icons, &all).is_empty(), "they're being asked for");
    }

    #[tokio::test]
    async fn a_site_that_cannot_be_reached_is_tried_again_soon_and_keeps_its_icon() {
        let icons = icons(vec![("old.dev", known(Some(drawn()), 31 * 24))]);
        let name = "old.dev".to_owned();
        let (_, site) = icons.due(vec![name.clone()]).remove(0);
        site.look(&name).await;
        assert_eq!(icons.drawn(&name), Some(drawn()));
        let now = now_ms();
        assert!(!site.is_due(&name, now));
        assert!(site.is_due(&name, after(now, TRY_AGAIN_AFTER)));
    }

    #[test]
    fn only_so_many_are_wanted_and_the_popular_ones_always_are() {
        let mut state = State::default();
        for at in 0..100 {
            let server = json!({"type": "http", "url": format!("https://mcp{at}.acme.dev/")});
            state.apply(Op::Connector {
                id: ConnectorId::made_at(at),
                name: "One".into(),
                server: from_value(server).unwrap(),
            });
        }
        let wanted = wanted(&state);
        assert_eq!(wanted.len(), MOST_SITES);
        assert!(popular_sites().all(|site| wanted.contains(site)));
        assert!(wanted.contains("mcp0.acme.dev"), "the first ones stay");
        assert!(!wanted.contains("mcp99.acme.dev"));
    }
}
