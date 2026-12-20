use super::{
    keeping::put_files,
    offers::{Offer, yours},
    requests::{add_extension, get_offers, get_package},
    *,
};
use crate::gateway::{
    GatewayError, Keep, While,
    bench::{Bench, Laptop, Worker, project},
    shared::access::Caller,
};
use meh_link::{
    api::{
        News, Scope, What,
        extensions::{
            AddExtension, ExtensionFrom, GetExtensionPackage, GetOfferedExtensions, KeepExtension,
            OfferedExtension, Yours,
        },
        settings::Change,
        work::{Key, Kind},
    },
    release::Version,
    shared::setting::CantSet,
};
use meh_proto::{
    extension::{Brings, Kept},
    id::ProjectId,
};
use serde_json::{Value, json};

const TOY: &str = "own:toy";
const OLD: &str = "0.0.1";

fn toy(scopes: &Value, code: &str) -> Package {
    let manifest = json!({
        "name": "toy", "description": "A toy", "homepage": "https://toy.dev",
        "extensions": {"tools.meh": {
            "api": 1, "panel": {"name": "Toy", "icon": "box"}, "scopes": scopes,
        }},
    });
    Package::new(manifest.to_string(), code)
}

fn from(release: &str, package: Package) -> Package {
    let release = Some(release.to_owned());
    Package { release, ..package }
}

fn running(mut package: Package, command: &str) -> Package {
    let servers = json!({"mcpServers": {"toy": {"command": command}}});
    let servers = servers.to_string().into();
    package.files.insert("mcp.json".to_owned(), servers);
    package
}

fn checking(mut package: Package) -> Package {
    let mut manifest: Value = serde_json::from_str(&package.manifest).unwrap();
    manifest["extensions"]["tools.meh"]["checks"] = json!(true);
    package.manifest = manifest.to_string().into();
    package
}

struct Office {
    bench: Bench,
    laptop: Laptop,
}

impl Office {
    fn offering(package: Package) -> Self {
        let bench = Bench::new();
        let laptop = Laptop::joins(&bench.gateway);
        let its = Self { bench, laptop };
        its.offers(package);
        its
    }

    fn offers(&self, package: Package) {
        let offered = vec![Offer::of(package).unwrap()];
        let mut core = self.bench.gateway.core();
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.change(|state: &mut State| state.offered = offered);
            Ok(())
        })
        .unwrap();
        follow(&mut core.view());
    }

    fn has(&self, package: Package) {
        let extension = TOY.to_owned();
        let keeps = KeepExtension { extension, package };
        let mut core = self.bench.gateway.core();
        core.save(While::ItMoves, Keep::ForSure, |step| {
            put_files(step, &keeps.package)?;
            step.set(&keeps)
        })
        .unwrap();
    }

    fn turned(&self, on: bool) {
        let id = TOY.to_owned();
        self.bench
            .gateway
            .set(Change::TurnExtension { extension: id, on })
            .unwrap();
    }

    fn removes(&self) {
        let extension = TOY.to_owned();
        self.bench
            .gateway
            .set(Change::RemoveExtension { extension })
            .unwrap();
    }

    fn caller(&self) -> Caller {
        let gateway = &self.bench.gateway;
        gateway.lets_in(self.laptop.id, &[Scope::Admin]).unwrap()
    }

    async fn offered(&self) -> OfferedExtension {
        let gateway = self.bench.gateway.clone();
        let offers = get_offers(gateway, self.caller(), GetOfferedExtensions {}).await;
        offers.unwrap().offers.remove(0)
    }

    async fn asks(&self, from: ExtensionFrom) -> Result<()> {
        let gateway = self.bench.gateway.clone();
        add_extension(gateway, self.caller(), AddExtension { from }).await
    }

    async fn adds(&self, mark: &str) -> Result<()> {
        let (extension, mark) = (TOY.to_owned(), mark.to_owned());
        self.asks(ExtensionFrom::Offer { extension, mark }).await
    }

    async fn keeps(&self, package: Package) -> Result<()> {
        self.asks(ExtensionFrom::Tried { package }).await
    }

    fn kept(&self) -> Option<Kept> {
        let index = self.bench.gateway.index();
        index.state.extensions.get(TOY).cloned()
    }

    fn mark(&self) -> String {
        self.kept().unwrap().mark
    }

    fn is_on(&self) -> bool {
        !self
            .bench
            .gateway
            .index()
            .state
            .extensions_off
            .contains(TOY)
    }

    async fn files(&self, mark: String) -> Result<Package> {
        let gateway = self.bench.gateway.clone();
        let asked = GetExtensionPackage { mark };
        let file = get_package(gateway, self.caller(), asked).await?;
        Ok(serde_json::from_slice(&file.bytes.0).unwrap())
    }

    fn packages(&self) -> Vec<String> {
        let mut core = self.bench.gateway.core();
        let in_memory: Vec<_> = core
            .view()
            .mine::<State>()
            .packages
            .keys()
            .cloned()
            .collect();
        drop(core);
        let again = self.bench.opened_again();
        let mut core = again.core();
        let saved: Vec<_> = core
            .view()
            .mine::<State>()
            .packages
            .keys()
            .cloned()
            .collect();
        assert_eq!(in_memory, saved);
        saved
    }

    fn works(&self) -> tokio::task::JoinHandle<()> {
        tokio::spawn(self.bench.gateway.clone().works())
    }

    async fn is_updated_to(&self, mark: &str) {
        meh_testing::until(async || self.mark(), |its| its == mark).await;
    }

    async fn updates(&self, mark: &str) -> Result<()> {
        let (extension, mark) = (TOY.to_owned(), mark.to_owned());
        self.asks(ExtensionFrom::Update { extension, mark }).await
    }

    fn is_due(&self) -> bool {
        let mut core = self.bench.gateway.core();
        let view = core.view();
        !updating::due(view.mine(), &view.index().state, Version::own()).is_empty()
    }
}

#[tokio::test]
async fn an_offer_is_added_as_it_was_shown_and_only_once() {
    let package = toy(&json!({"say": true}), "1");
    let its = Office::offering(package.clone());
    let shown = its.offered().await;
    let expected = OfferedExtension {
        extension: TOY.into(),
        name: "Toy".into(),
        icon: "box".into(),
        about: "A toy".into(),
        site: Some("https://toy.dev".into()),
        brings: Brings {
            panel: true,
            ..Brings::default()
        },
        api: 1,
        scopes: json!({"say": true}),
        runs: None,
        needs: None,
        mark: package.mark(),
        yours: Yours::Nothing,
    };
    assert_eq!(shown, expected);

    its.offers(toy(&json!({"say": true, "read": true}), "2"));
    let changed = its.adds(&shown.mark).await.unwrap_err();
    assert!(changed.to_string().contains("changed since"), "{changed}");
    assert_eq!((its.kept(), its.packages()), (None, vec![]));

    its.offers(package.clone());
    let before = its.bench.audited().len();
    for _ in 0..2 {
        its.adds(&shown.mark).await.unwrap();
    }
    assert_eq!(its.bench.audited()[before..], ["added the extension toy"]);
    let kept = its.kept().unwrap();
    assert_eq!(kept.mark, package.mark());
    assert_eq!(kept.release, Some(Version::own().to_string()));
    assert_eq!(kept.package(), None, "its files aren't in the settings");
    assert_eq!(its.offered().await.yours, Yours::Current);
    assert_eq!(its.files(kept.mark).await.unwrap(), package);
}

#[tokio::test]
async fn what_isnt_offered_or_kept_isnt_there() {
    let its = Office::offering(toy(&json!({}), "1"));
    let extension = "own:other".to_owned();
    let mark = "1".to_owned();
    let other = its.asks(ExtensionFrom::Offer { extension, mark }).await;
    assert!(other.unwrap_err().to_string().contains("isn't offered"));
    let gone = its.files(its.offered().await.mark).await.unwrap_err();
    assert!(matches!(gone, GatewayError::CantSet(CantSet::Gone(_))));
}

#[tokio::test]
async fn adding_happens_whole_or_not_at_all() {
    let its = Office::offering(toy(&json!({}), "1"));
    let state = its.bench.gateway.lets_in(its.laptop.id, &[Scope::Admin]);
    let caller = state.unwrap();
    let mark = its.offered().await.mark;
    let refused = its.bench.refused_at_each_write(|| {
        let (extension, mark) = (TOY.to_owned(), mark.clone());
        let from = ExtensionFrom::Offer { extension, mark };
        let mut core = its.bench.gateway.core();
        core.act(&caller, Keep::ForSure, |step| keeping::add(step, from))
    });
    assert!(refused >= 2, "{refused}");
}

#[tokio::test]
async fn an_update_that_wants_nothing_more_comes_by_itself_and_changes_no_choice() {
    let scopes = json!({"say": true});
    let its = Office::offering(toy(&json!({}), "0"));
    let id = ProjectId::made_at(1);
    its.bench.gateway.set(project(id, "api")).unwrap();
    its.has(from(OLD, toy(&scopes, "1")));
    its.turned(false);
    let (by, choice) = (TOY.to_owned(), Some(json!("this")));
    let chosen = Change::ProjectChoice {
        project: id,
        by,
        choice,
    };
    its.bench.gateway.set(chosen).unwrap();

    let newer = toy(&scopes, "2");
    its.offers(newer.clone());
    assert_eq!(
        its.offered().await.yours,
        Yours::Older { wants_more: false }
    );
    let _works = its.works();
    its.is_updated_to(&newer.mark()).await;
    let kept = its.kept().unwrap();
    assert_eq!(kept.release, Some(Version::own().to_string()));
    assert!(!its.is_on());
    let state = its.bench.gateway.index().state;
    assert_eq!(state.projects[&id].choices[TOY], json!("this"));
    assert_eq!(its.packages(), [newer.mark()]);
    assert!(!its.is_due(), "nothing's left to do");
}

#[tokio::test]
async fn an_update_that_wants_more_waits_until_its_agreed_to() {
    let old = running(toy(&json!({"read": ["coverage"]}), "1"), "toy");
    for newer in [
        running(toy(&json!({"read": true}), "2"), "toy"),
        running(toy(&json!({"read": ["coverage"]}), "2"), "other"),
        running(
            toy(&json!({"read": ["coverage"], "microphone": true}), "2"),
            "toy",
        ),
    ] {
        let its = Office::offering(old.clone());
        its.has(from(OLD, old.clone()));
        its.turned(false);
        let works = its.works();
        its.is_updated_to(&old.mark()).await;
        its.offers(newer.clone());
        let offer = its.offered().await;
        assert_eq!(offer.yours, Yours::Older { wants_more: true });
        assert!(!its.is_due());
        its.updates(&offer.mark).await.unwrap();
        assert_eq!(its.mark(), newer.mark());
        assert!(!its.is_on(), "updating doesn't turn it on");
        works.abort();
    }
}

#[tokio::test]
async fn one_of_your_own_is_never_replaced_by_an_offer() {
    let its = Office::offering(toy(&json!({}), "1"));
    let mine = toy(&json!({"say": true}), "mine");
    its.keeps(from(OLD, mine.clone())).await.unwrap();
    assert_eq!(its.kept().unwrap().release, None);
    let offer = its.offered().await;
    assert_eq!(offer.yours, Yours::Own);
    assert!(!its.is_due());
    let refused = its.adds(&offer.mark).await.unwrap_err();
    assert!(refused.to_string().contains("of your own"), "{refused}");
    assert_eq!(its.mark(), mine.mark());
}

#[tokio::test]
async fn one_you_tried_takes_the_place_of_what_you_had_and_is_on() {
    let its = Office::offering(toy(&json!({}), "1"));
    let offer = its.offered().await;
    its.adds(&offer.mark).await.unwrap();
    its.turned(false);
    let mine = toy(&json!({}), "mine");
    for _ in 0..2 {
        its.keeps(mine.clone()).await.unwrap();
    }
    assert_eq!((its.mark(), its.is_on()), (mine.mark(), true));
    assert_eq!(its.packages(), [mine.mark()]);
    let unnamed = Package::new("{}", "");
    its.keeps(unnamed).await.unwrap_err();
    let mut newer = toy(&json!({}), "newer");
    newer.manifest = newer
        .manifest
        .replacen("\"api\"", "\"later\":true,\"api\"", 1)
        .into();
    let refused = its.keeps(newer).await.unwrap_err();
    assert!(refused.to_string().contains("later"), "{refused}");
    let big = toy(&json!({}), &"x".repeat(Package::LARGEST));
    its.keeps(big).await.unwrap_err();
    assert_eq!(its.packages(), [mine.mark()]);
}

#[test]
fn whats_newer_and_wants_more_is_judged_by_release_and_contents() {
    let own: Version = "0.1.0-dev.8".parse().unwrap();
    let say = json!({"say": true});
    let old = toy(&say, "1");
    let is = |had: Package, offered: &Package| {
        let mark = had.mark();
        let kept = [(TOY.to_owned(), Kept::without_files(&had))].into();
        let state = State {
            packages: [(mark, had)].into(),
            offered: vec![],
        };
        let settings = shared::State {
            extensions: kept,
            ..shared::State::default()
        };
        yours(&state, &settings, &Offer::of(offered.clone()).unwrap(), own)
    };
    let before = "0.1.0-dev.7";
    let older = |wants_more| Yours::Older { wants_more };
    let had = || from(before, old.clone());
    let better = toy(&say, "2");
    assert_eq!(is(had(), &old), Yours::Current);
    assert_eq!(is(had(), &better), older(false));
    assert_eq!(is(had(), &toy(&json!({}), "2")), older(false));
    assert_eq!(is(had(), &running(better.clone(), "toy")), older(true));
    let unread = from(before, toy(&json!({"microphone": true}), "1"));
    assert_eq!(is(unread, &better), older(true));
    let ran = from(before, running(old.clone(), "toy"));
    assert_eq!(is(ran.clone(), &better), older(false));
    assert_eq!(is(ran, &running(better.clone(), "toy")), older(false));
    let checks = checking(running(better.clone(), "toy"));
    let ran = from(before, running(old.clone(), "toy"));
    assert_eq!(is(ran, &checks), older(false));
    assert_eq!(
        is(from("0.1.0-dev.8", old.clone()), &better),
        Yours::Current
    );
    assert_eq!(
        is(from("0.1.0-dev.9", old.clone()), &better),
        Yours::Current
    );
    assert_eq!(is(old.clone(), &better), Yours::Own);
    assert_eq!(is(old.clone(), &old), Yours::Current);
}

#[tokio::test]
async fn one_from_before_releases_were_kept_is_updated_from_then_on() {
    let same = toy(&json!({}), "1");
    let its = Office::offering(same.clone());
    its.has(same);
    let _works = its.works();
    let released = |kept: &Option<Kept>| kept.as_ref().is_some_and(|it| it.release.is_some());
    meh_testing::until(async || its.kept(), released).await;
}

#[tokio::test]
async fn nothing_is_updated_while_updates_are_off() {
    let newer = toy(&json!({}), "2");
    let its = Office::offering(newer.clone());
    let updates = |on| {
        let change = Change::AutomaticUpdates { on };
        its.bench.edits(|state| state.no_updates = !on).unwrap();
        change
    };
    updates(false);
    its.has(from(OLD, toy(&json!({}), "1")));
    assert!(!its.is_due());
    let yours = its.offered().await.yours;
    assert_eq!(yours, Yours::Older { wants_more: false });
    updates(true);
    assert!(its.is_due());
    let _works = its.works();
    its.is_updated_to(&newer.mark()).await;
}

#[tokio::test]
async fn one_thats_removed_before_its_updated_stays_removed() {
    let its = Office::offering(toy(&json!({}), "2"));
    let on_trial = its.bench.gateway.holds_what_cant_go_back();
    let _works = its.works();
    let old = toy(&json!({}), "1");
    its.has(from(OLD, old.clone()));
    tokio::task::yield_now().await;
    assert_eq!(its.mark(), old.mark(), "not on trial");
    its.removes();
    let update = Key::new(Kind::ExtensionUpdates, "");
    let now_ms = crate::now_ms();
    let update = its.bench.gateway.with(|core| {
        let mut view = core.view();
        view.work(|work| work.now(&update, now_ms))
    });
    drop(on_trial);
    update.ends().await.unwrap();
    assert_eq!((its.kept(), its.packages()), (None, vec![]));
}

#[tokio::test]
async fn an_update_never_brings_back_one_that_was_removed_meanwhile() {
    let its = Office::offering(toy(&json!({"say": true}), "2"));
    its.has(from(OLD, toy(&json!({}), "1")));
    let offer = its.offered().await;
    assert_eq!(offer.yours, Yours::Older { wants_more: true });
    its.removes();
    let gone = its.updates(&offer.mark).await.unwrap_err();
    assert!(matches!(gone, GatewayError::CantSet(CantSet::Gone(_))));
    assert_eq!((its.kept(), its.packages()), (None, vec![]));
}

#[tokio::test]
async fn an_update_waits_until_a_new_mehd_is_known_to_work() {
    let newer = toy(&json!({}), "2");
    let its = Office::offering(newer.clone());
    let on_trial = its.bench.gateway.holds_what_cant_go_back();
    let _works = its.works();
    let old = toy(&json!({}), "1");
    its.has(from(OLD, old.clone()));
    tokio::task::yield_now().await;
    assert_eq!(its.mark(), old.mark());
    drop(on_trial);
    its.is_updated_to(&newer.mark()).await;
}

#[tokio::test]
async fn the_news_has_no_files_and_an_order_for_a_worker_has_them() {
    let package = toy(&json!({}), "1");
    let its = Office::offering(package.clone());
    let mut worker = Worker::joins(&its.bench.gateway, 2);
    let (_, mut news) = its.bench.gateway.news();
    its.adds(&package.mark()).await.unwrap();
    let mut told = std::iter::from_fn(|| news.try_recv().ok());
    let told = told.find_map(|(_, news)| match news {
        News::State { state, .. } => Some(state.extensions[TOY].package()),
        _ => None,
    });
    assert_eq!(told, Some(None));
    let has_files = |what: &What| {
        let What::State(order) = what else {
            return false;
        };
        let kept = order.state.extensions.get(TOY);
        kept.is_some_and(|kept| kept.package().is_some_and(|its| its.is_same(&package)))
    };
    worker.is_asked(has_files).await;
}

#[tokio::test]
async fn an_older_app_that_reads_late_gets_the_files_there_are_now() {
    let its = Office::offering(toy(&json!({}), "1"));
    let (first, second) = (toy(&json!({}), "1"), toy(&json!({}), "2"));
    its.keeps(first).await.unwrap();
    let late = its.bench.gateway.index().state;
    its.keeps(second.clone()).await.unwrap();
    let read = |state: &shared::State| {
        let mut core = its.bench.gateway.core();
        let state = with_files(&core.view(), state.clone());
        state.extensions.get(TOY).and_then(|kept| kept.package())
    };
    assert!(read(&late).unwrap().is_same(&second));
    its.removes();
    assert_eq!(read(&late), None);
}

#[tokio::test]
async fn one_that_cant_be_read_keeps_its_files() {
    let its = Office::offering(toy(&json!({}), "1"));
    let package = toy(&json!({}), "mine");
    its.keeps(package.clone()).await.unwrap();
    let row = |change: &str| {
        let database = rusqlite::Connection::open(its.bench.database()).unwrap();
        let sql = format!("UPDATE settings SET json = {change} WHERE kind = 'extension'");
        assert_eq!(database.execute(&sql, []).unwrap(), 1);
    };
    row("json_set(json, '$.off', 'from a newer meh')");
    let older = its.bench.opened_again();
    assert!(older.index().state.extensions.is_empty());
    older.set(project(ProjectId::made_at(1), "api")).unwrap();
    drop(older);
    row("json_set(json, '$.off', json('false'))");
    let newer = its.bench.opened_again();
    let mark = newer.index().state.extensions[TOY].mark.clone();
    let mut core = newer.core();
    assert_eq!(core.view().mine::<State>().packages[&mark], package);
}

#[test]
fn what_meh_offers_can_be_read_and_kept() {
    let all = offers::all();
    assert!(!all.is_empty());
    for offer in all {
        assert!(offer.package.fits(), "{}", offer.id);
        let shown = offer.shown(Yours::Nothing);
        let words = [&shown.name, &shown.icon, &shown.about];
        assert!(words.iter().all(|it| !it.is_empty()), "{shown:?}");
        assert!(shown.site.is_some() && shown.api > 0, "{shown:?}");
        offer.package.is_all_known().unwrap();
        assert_eq!(
            shown.runs,
            offer.package.program().unwrap().map(|it| it.words())
        );
    }
}
