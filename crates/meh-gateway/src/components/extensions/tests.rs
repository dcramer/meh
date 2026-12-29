mod agreeing;
mod from_repository;
mod odd;

use super::{
    offers::{Offer, yours},
    requests::{add_extension, get_offers, get_package, write_to_account},
    view_model::RequestedPermissions,
    *,
};
use crate::{
    Gateway, GatewayError, Keep, While,
    bench::{
        Bench, Laptop, Worker,
        acme::{self, Acme},
        hello, project,
    },
    shared::{access::Caller, sign_ins},
};
use meh_link::{
    api::{
        GatewayRequest, News, Scope, WorkerInfo,
        background_jobs::{JobKey, JobKind},
        extensions::{
            AddExtension, DeviceScope, ExtensionFrom, GetExtensionPackage, GetExtensions,
            GetOfferedExtensions, InPieces, OfferedExtension, WriteToAccount, Written, Yours,
        },
        mcp::Links,
        settings::{Change, Grouped},
    },
    release::Version,
    shared::{Destination, GITHUB, setting::CantSet},
};
use meh_proto::{
    extension::{
        API, ExtensionCapabilities, ExtensionId, InstalledExtension, Ours, Runs, SINCE_PI_MESSAGES,
        as_written, ours_in, own_id,
    },
    id::{ClickId, ProjectId},
    profile::Harness,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const TOY: &str = "own:toy";
const OLD: &str = "0.0.1";

fn toy(scopes: &Value, code: &str) -> Package {
    let manifest = json!({
        "name": "toy", "description": "A toy", "homepage": "https://toy.dev",
        "extensions": {"tools.meh": {
            "api": 11, "panel": {"name": "Toy", "icon": "box"}, "scopes": scopes,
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

fn reaching(url: &str, scope: &str) -> Package {
    let account = json!({
        "authorize": "https://toy.dev/authorize", "token": "https://toy.dev/token",
        "client": "c1", "scopes": [scope], "hosts": {"mcp.toy.dev": "Bearer"},
    });
    let ours = json!({"api": 11, "name": "Toy", "account": account});
    let all = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": ours}});
    let mut package = Package::new(all.to_string(), "");
    let servers = json!({"mcpServers": {"toy": {"type": "http", "url": url}}});
    let servers = servers.to_string().into();
    package.files.insert("mcp.json".to_owned(), servers);
    package
}

fn with_a_command(mut package: Package, version: &str) -> Package {
    let mut manifest: Value = serde_json::from_str(&package.manifest).unwrap();
    let get = json!({"linux-x64": {"url": "https://toy.dev/toy", "sha256": "0a".repeat(32)}});
    let ours = &mut manifest["extensions"]["tools.meh"];
    ours["account"]["commands"] = json!({"toy": {"version": version, "get": get}});
    package.manifest = manifest.to_string().into();
    package
}

fn checking(mut package: Package) -> Package {
    let mut manifest: Value = serde_json::from_str(&package.manifest).unwrap();
    manifest["extensions"]["tools.meh"]["server"] = json!({"check": true});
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
            step.change(|state: &mut State| {
                state.offered = offered;
                state.shipped.clear();
            });
            Ok(())
        })
        .unwrap();
        follow(&mut core.view());
    }

    fn has(&self, package: Package) {
        self.bench.gateway.keeps(TOY, package);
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
        let offers = get_offers(gateway, self.caller(), GetOfferedExtensions::OURS).await;
        offers.unwrap().offers.remove(0)
    }

    async fn asks(&self, from: ExtensionFrom) -> Result<()> {
        let gateway = self.bench.gateway.clone();
        let agrees_to = None;
        let asked = AddExtension { from, agrees_to };
        add_extension(gateway, self.caller(), asked).await.map(drop)
    }

    async fn adds(&self, mark: &str) -> Result<()> {
        let (extension, mark) = (TOY.to_owned(), mark.to_owned());
        self.asks(ExtensionFrom::Offer { extension, mark }).await
    }

    async fn keeps(&self, package: Package) -> Result<()> {
        self.asks(ExtensionFrom::Tried { package }).await
    }

    fn kept(&self) -> Option<InstalledExtension> {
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
        let ours = shipped::all(&Apps::default()).into_iter();
        let ours: Vec<_> = ours.map(|offer| offer.mark).collect();
        let theirs = saved.into_iter().filter(|mark| !ours.contains(mark));
        theirs.collect()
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
        brings: ExtensionCapabilities {
            panel: true,
            ..ExtensionCapabilities::default()
        },
        ours: json!({"api": 11, "panel": {"name": "Toy", "icon": "box"}, "scopes": {"say": true}}),
        to_older: InPieces::default(),
        runs: None,
        experimental: false,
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
        let agrees_to = None;
        let asked = AddExtension { from, agrees_to };
        core.act(&caller, Keep::ForSure, |step| {
            keeping::add(step, asked).map(drop)
        })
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
    let state = its.bench.gateway.index().state;
    assert_eq!(state.projects[&id].choices[TOY], json!("this"));
    assert_eq!(its.packages(), [newer.mark()]);
    assert!(!its.is_due(), "nothing's left to do");
}

fn with_tools_and_a_command(version: &str) -> Package {
    with_a_command(reaching("https://mcp.toy.dev/mcp", "all"), version)
}

fn with_only_a_command(version: &str) -> Package {
    let mut package = with_tools_and_a_command(version);
    package.files.remove("mcp.json");
    package
}

#[tokio::test]
async fn an_update_that_adds_tools_turns_nothing_on_in_a_group() {
    let (at_work, outside) = (ProjectId::made_at(1), ProjectId::made_at(2));
    let before = with_only_a_command("1.0.0");
    let newer = with_tools_and_a_command("1.0.1");
    for (before, is_added_again, is_on_at_work) in [
        (before.clone(), false, false),
        (before, true, true),
        (with_tools_and_a_command("1.0.0"), false, true),
    ] {
        let its = Office::offering(before.clone());
        for id in [at_work, outside] {
            its.bench.gateway.set(project(id, "api")).unwrap();
        }
        let group = Some("Work".to_owned());
        let of = Grouped::Project(at_work);
        its.bench.gateway.set(Change::Group { of, group }).unwrap();
        its.has(from(OLD, before));
        its.offers(newer.clone());
        if is_added_again {
            its.turned(false);
            its.adds(&newer.mark()).await.unwrap();
        } else {
            its.updates(&newer.mark()).await.unwrap();
        }
        assert_eq!(its.mark(), newer.mark());
        for gateway in [&its.bench.gateway, &its.bench.opened_again()] {
            let state = gateway.index().state;
            assert!(state.uses(outside, TOY));
            assert_eq!(state.uses(at_work, TOY), is_on_at_work);
        }
    }
}

#[tokio::test]
async fn one_that_got_tools_while_it_was_off_starts_as_a_new_one() {
    let its = Office::offering(with_only_a_command("1.0.0"));
    let (id, group) = (ProjectId::made_at(1), Some("Work".to_owned()));
    let of = Grouped::Project(id);
    its.bench.gateway.set(project(id, "api")).unwrap();
    its.bench.gateway.set(Change::Group { of, group }).unwrap();
    its.has(with_only_a_command("1.0.0"));
    its.turned(false);
    its.has(with_tools_and_a_command("1.0.1"));
    its.turned(true);
    assert!(its.bench.gateway.index().state.uses(id, TOY));
}

#[tokio::test]
async fn an_update_from_meh_that_wants_more_installs_itself_unless_updates_are_off() {
    let old = running(toy(&json!({"read": ["coverage"]}), "1"), "toy");
    for newer in [
        running(toy(&json!({"read": true}), "2"), "toy"),
        running(toy(&json!({"read": ["coverage"]}), "2"), "other"),
        running(
            toy(&json!({"read": ["coverage"], "microphone": true}), "2"),
            "toy",
        ),
    ] {
        for updates_itself in [true, false] {
            let its = Office::offering(old.clone());
            its.has(from(OLD, old.clone()));
            let works = its.works();
            its.is_updated_to(&old.mark()).await;
            let updates = Change::AutomaticUpdates { on: updates_itself };
            its.bench.gateway.set(updates).unwrap();
            its.offers(newer.clone());
            if !updates_itself {
                let offer = its.offered().await;
                assert_eq!(offer.yours, Yours::Older { wants_more: true });
                assert!(!its.is_due());
                its.updates(&offer.mark).await.unwrap();
            }
            its.is_updated_to(&newer.mark()).await;
            works.abort();
        }
    }
}

#[tokio::test]
async fn one_that_was_only_turned_off_is_offered_and_added_as_it_is_now() {
    let its = Office::offering(toy(&json!({}), "1"));
    let old = its.offered().await.mark;
    its.adds(&old).await.unwrap();
    its.turned(false);
    let offer = its.offered().await;
    assert_eq!((&offer.mark, offer.yours), (&old, Yours::Nothing));

    let newer = toy(&json!({}), "2");
    its.offers(newer.clone());
    let refused = its.updates(&newer.mark()).await.unwrap_err();
    assert!(!its.is_on(), "{refused}");
    its.adds(&newer.mark()).await.unwrap();
    assert!(its.is_on());
    assert_eq!(its.mark(), newer.mark());
}

#[tokio::test]
async fn one_of_your_own_that_was_turned_off_comes_back_as_yours() {
    let its = Office::offering(toy(&json!({}), "1"));
    let mine = toy(&json!({"say": true}), "mine");
    its.keeps(mine.clone()).await.unwrap();
    its.turned(false);
    let offer = its.offered().await;
    assert_eq!((&offer.mark, offer.yours), (&mine.mark(), Yours::Nothing));
    its.adds(&offer.mark).await.unwrap();
    assert!(its.is_on());
    assert_eq!(
        (its.mark(), its.kept().unwrap().release),
        (mine.mark(), None)
    );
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
    assert!(refused.to_string().contains("with that name"), "{refused}");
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
        let kept = [(TOY.to_owned(), InstalledExtension::without_files(&had))].into();
        let state = State {
            packages: [(mark, Loaded::of(had))].into(),
            offered: vec![],
            shipped: vec![],
            catalogs: Catalogs::new(),
            databases: DbPool::new(Path::new("")),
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
    let (at, reads) = ("https://mcp.toy.dev/mcp", "org:read");
    let had = || from(before, reaching(at, reads));
    assert_eq!(is(had(), &toy(&json!({}), "2")), older(false));
    assert_eq!(is(from(before, better.clone()), &had()), older(true));
    let further = reaching("https://mcp.toy.dev/all", reads);
    assert_eq!(is(had(), &further), older(true));
    assert_eq!(is(had(), &reaching(at, "org:write")), older(true));
    let saying = |settings: Value| {
        let mut its = acme::package(|its| its["settings"] = settings);
        its.manifest = its
            .manifest
            .replace(r#""name":"acme""#, r#""name":"toy""#)
            .into();
        from(before, its)
    };
    for more in [json!({"exports": "sentry"}), json!({"writes": true})] {
        let (without, with) = (|| saying(json!({})), || saying(more.clone()));
        assert_eq!(is(without(), &with()), older(true), "{more}");
        assert_eq!(is(with(), &without()), older(false), "{more}");
    }
    assert_eq!(is(old.clone(), &old), Yours::Own);
}

#[tokio::test]
async fn your_own_copy_of_one_of_mehs_stays_yours() {
    let same = toy(&json!({}), "1");
    let its = Office::offering(same.clone());
    its.keeps(same.clone()).await.unwrap();
    assert_eq!(its.offered().await.yours, Yours::Own);
    assert!(!its.is_due());
    its.offers(toy(&json!({}), "2"));
    assert!(!its.is_due());
    assert_eq!(
        (its.mark(), its.kept().unwrap().release),
        (same.mark(), None)
    );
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
    meh_testing::comes_to_rest().await;
    assert_eq!(its.mark(), old.mark(), "not on trial");
    its.removes();
    let update = JobKey::new(JobKind::ExtensionUpdates, "");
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
    meh_testing::comes_to_rest().await;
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
    let has_files = |what: &GatewayRequest| {
        let GatewayRequest::State(order) = what else {
            return false;
        };
        let kept = order.state.extensions.get(TOY);
        kept.is_some_and(|kept| kept.package().is_some_and(|its| its.is_same(&package)))
    };
    worker.is_asked(has_files).await;
}

#[tokio::test]
async fn an_older_client_gets_the_newest_and_only_what_doesnt_draw() {
    let its = Office::offering(toy(&json!({}), "0"));
    let reaches = |scope| reaching("https://mcp.toy.dev", scope);
    let told = |mut state: shared::State| {
        let mut core = its.bench.gateway.core();
        as_known_to_a_client(&core.view(), &mut state, 8);
        state.extensions.remove(TOY).unwrap()
    };

    its.keeps(reaches("read")).await.unwrap();
    let before = its.bench.gateway.index().state;
    assert!(told(before.clone()).is_known_to(8));
    its.keeps(reaches("write")).await.unwrap();
    let late = told(before);
    assert!(late.is_known_to(8) && late.manifest.contains("write"));

    let draws = toy(&json!({}), "ui.text(1)");
    its.keeps(draws.clone()).await.unwrap();
    let kept = told(its.bench.gateway.index().state);
    assert!(kept.is_known_to(8) && kept.mark != draws.mark());
    let sent = its.files(kept.mark.clone()).await.unwrap();
    assert_eq!((sent.mark(), &sent.manifest), (kept.mark, &kept.manifest));
    assert!(sent.code.ends_with(&*draws.code) && sent.code != draws.code);

    let mut from_before = toy(&json!({}), "1");
    from_before.manifest = from_before.manifest.replace("11", "9").into();
    its.keeps(from_before.clone()).await.unwrap();
    let same = told(its.bench.gateway.index().state);
    let is = (from_before.mark(), from_before.manifest);
    assert_eq!((same.mark, same.manifest), is);
}

const KNOWN_TO_0_2_0: u32 = 8;
const KNOWN_TO_THE_NIGHTLY_AFTER: u32 = 9;
const KNOWN_SINCE_THE_NEW_SHAPE: u32 = 11;

fn as_an_older_one_gets_it(gateway: &Gateway, api: u32) -> [shared::State; 2] {
    let state = gateway.index().state;
    let mut core = gateway.core();
    let view = core.view();
    let (mut device, mut app) = (state.clone(), state.clone());
    for kept in device.extensions.values_mut() {
        let package = &view.mine::<State>().packages[&kept.mark].package;
        *kept = kept.clone().with_files_of(package);
    }
    without_newer_for(&view, &mut device, api);
    as_known_to_a_client(&view, &mut app, api);
    [device, app]
}

#[tokio::test]
async fn an_older_device_and_app_keep_all_that_ours_bring() {
    let its = Shipping::started().await;
    its.ships(shipped_with("c1"));
    let gateway = &its.bench.gateway;
    for name in meh_bundle::names().filter(|name| !shipped::comes_with_meh(name)) {
        gateway.keeps(&own_id(name), meh_bundle::package(name));
    }
    let now = gateway.index().state;
    assert_eq!(now.extensions.len(), meh_bundle::names().count());
    let brings = |kept: &InstalledExtension| {
        let mut ours = ours_in(&kept.manifest).unwrap();
        ours.commands.retain(|_, its| its.downloads().is_some());
        let drawn = ours.drawn_parts();
        let of_an_account = (ours.settings_write(), ours.exports_threads());
        let adapted = ours.agent.filter(|its| its.adapter.is_some());
        let installed = adapted.and_then(|its| its.program);
        let installed = installed.map(|its| its.since);
        (drawn, of_an_account, ours.commands, installed)
    };
    for api in [
        KNOWN_TO_0_2_0,
        KNOWN_TO_THE_NIGHTLY_AFTER,
        KNOWN_SINCE_THE_NEW_SHAPE,
        18,
    ] {
        let [device, app] = as_an_older_one_gets_it(gateway, api);
        for (id, kept) in &now.extensions {
            let (full, package_size) = {
                let mut core = gateway.core();
                let view = core.view();
                let package = full_package(&view, &kept.mark).unwrap();
                let files_size: usize = package
                    .files
                    .iter()
                    .map(|(path, text)| path.len() + text.len())
                    .sum();
                let size = package.manifest.len() + package.code.len() + files_size;
                (kept.clone().with_files_of(&package), size)
            };
            if api < 18 && id == SENTRY && package_size > Package::LARGEST_SENT_WHOLE {
                assert_eq!(full.as_known_to(api), None, "{id} api {api}");
                assert!(!device.has_on(id), "{id} should be off on api {api}");
                assert!(!app.extensions[id].is_known_to(api), "{id}");
                continue;
            }
            for gets in [&device, &app] {
                let older = gets.extensions.get(id);
                let older = older.unwrap_or_else(|| panic!("{id} is gone"));
                assert!(older.is_known_to(api), "{id}");
                assert_eq!(gets.has_on(id), now.has_on(id), "{id}");
                assert_eq!(brings(older), brings(kept), "{id}");
                assert_eq!(older.account(), kept.account(), "{id}");
                assert_eq!(older.agent(id), kept.agent(id), "{id}");
                assert_eq!(older.name(), kept.name(), "{id}");
                if older.is_an_agent() && older.agent_with_an_adapter().is_none() {
                    let its = &as_written(&older.manifest)["agent"];
                    let mut all = its.as_object().unwrap().keys();
                    let mut known = vec!["in_meh", "makers", "speaks"];
                    if api >= KNOWN_SINCE_THE_NEW_SHAPE {
                        known.extend(["sandbox", "sign_in", "local"]);
                    }
                    if api >= 13 {
                        known.push("program");
                    }
                    assert!(all.all(|field| known.contains(&&**field)), "{its}");
                }
                if id != "pi" {
                    assert_eq!(older.provider(), kept.provider(), "{id}");
                }
            }
        }
        assert!(device.has_on("own:graph") && app.has_on("own:graph"));
        assert!(device.extensions["pi"].agent_with_an_adapter().is_some());
        assert!(app.extensions["openrouter"].provider().is_some());
    }
}

#[tokio::test]
async fn a_click_in_an_app_from_before_still_changes_something_at_the_service() {
    let (acme, _bench) = Acme::opens().await;
    let gateway = &acme.gateway;
    acme.keeps(acme::package(|its| its["settings"]["writes"] = json!(true)));
    acme.signs_in().await;
    let things = "https://acme.dev/things";
    acme.says(things, 201, None, json!({"id": "7"}));
    let writes = async |click: u64, mark: &str| {
        let asked = WriteToAccount {
            extension: acme.id,
            drawn_for: acme.drawn_for(),
            mark: mark.to_owned(),
            click: ClickId::made_at(click),
            url: things.to_owned(),
            body: json!({"name": "a"}),
        };
        write_to_account(gateway.clone(), acme.caller(), asked).await
    };
    let id = acme.id.as_str();
    let now = gateway.index().state.extensions[id].mark.clone();
    let [_, app] = as_an_older_one_gets_it(gateway, KNOWN_TO_0_2_0);
    let older = app.extensions[id].mark.clone();
    assert_ne!(older, now);
    for (click, mark) in [(1, &now), (2, &older)] {
        let wrote = writes(click, mark).await.unwrap();
        assert!(matches!(wrote, Written::Answered { status: 201, .. }));
    }
    acme.keeps(acme::package(|its| {
        its["settings"] = json!({"writes": true})
    }));
    for (click, mark) in [(3, &now), (4, &older)] {
        let why = writes(click, mark).await.unwrap_err();
        assert!(why.to_string().contains("changed meanwhile"), "{why}");
    }
}

#[tokio::test]
async fn a_device_that_doesnt_know_what_one_is_made_for_hears_that_its_off_but_there() {
    let its = Office::offering(toy(&json!({}), "1"));
    let gateway = &its.bench.gateway;
    let mut worker = Worker::joins(gateway, 2);
    its.has(reaching("https://mcp.toy.dev/mcp", "org:read"));
    let kept = gateway.index().state.extensions[TOY].clone();
    let hears = |is_on: bool| {
        let kept = kept.clone();
        move |what: &GatewayRequest| {
            let GatewayRequest::State(order) = what else {
                return false;
            };
            let its = order.state.extensions.get(TOY);
            let is_there = its.is_some_and(|its| its.installation == kept.installation);
            is_there && order.state.has_on(TOY) == is_on
        }
    };
    let as_one_that = Links {
        knows_extensions: 1,
        knows_mixed_choices: false,
        asks_for_views: false,
        ..Links::OURS
    };
    worker.comes_back_as(gateway, as_one_that);
    worker.is_asked(hears(false)).await;
    worker.comes_back(gateway);
    worker.is_asked(hears(true)).await;
    assert!(gateway.index().state.has_on(TOY), "it's on for the others");
    let from_before: Links = serde_json::from_value(json!({"asks_for_tools": true})).unwrap();
    assert_eq!(from_before, as_one_that);
    let path = "/link/orders?asks_for_tools=true&knows_extensions=21&knows_mixed_choices=true&asks_for_views=true";
    assert_eq!(Links::OURS.path(), path);
}

#[tokio::test]
async fn a_device_that_isnt_chosen_gets_the_view_and_never_the_program() {
    let its = Office::offering(toy(&json!({}), "1"));
    let gateway = &its.bench.gateway;
    let mut worker = Worker::joins(gateway, 2);
    let mut checks = running(toy(&json!({}), "1"), "node");
    let ours = json!({"api": 11, "server": {"check": true}});
    let manifest =
        json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": ours}});
    checks.manifest = manifest.to_string().into();
    its.has(checks);
    let hears = |is_on: bool, has_files: bool| {
        move |what: &GatewayRequest| {
            let GatewayRequest::State(order) = what else {
                return false;
            };
            let its = order.state.extensions.get(TOY);
            order.state.has_on(TOY) == is_on
                && order.state.shows(TOY)
                && its
                    .and_then(InstalledExtension::package)
                    .is_some_and(|its| !its.code.is_empty() && its.files.is_empty() != has_files)
        }
    };
    worker.is_asked(hears(true, true)).await;
    let says_hello = |tags: &[&str]| {
        let info = WorkerInfo {
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
            ..WorkerInfo::default()
        };
        hello(info, [])
    };
    worker.reports(gateway, says_hello(&[]));
    let runs_on = |runs_on| {
        gateway.set(Change::RunExtensionOn {
            extension: TOY.to_owned(),
            from: gateway.index().state.runs_on(TOY).clone(),
            runs_on,
        })
    };
    runs_on(DeviceScope::tagged("gpu".into())).unwrap();
    worker.is_asked(hears(false, false)).await;
    assert!(gateway.index().state.has_on(TOY), "it's on for the others");

    let hello = says_hello(&["gpu"]);
    worker.reports(gateway, hello.clone());
    worker.is_asked(hears(true, true)).await;

    worker.comes_back(gateway);
    Worker::joins(gateway, 3);
    let hears_nothing = "a change to the settings doesn't tell it before it has said hello";
    let is_state = |what: &GatewayRequest| matches!(what, GatewayRequest::State(_));
    assert!(worker.wasnt_asked(is_state), "{hears_nothing}");
    worker.reports(gateway, hello.clone());
    worker.is_asked(hears(true, true)).await;
    worker.comes_back(gateway);
    worker.reports(gateway, says_hello(&[]));
    assert!(worker.wasnt_asked(hears(true, true)), "its GPU is gone");
    let again = its.bench.opened_again().index().state;
    assert_eq!(again.runs_on(TOY), &DeviceScope::tagged("gpu".into()));
    runs_on(DeviceScope::EVERY).unwrap();
    assert!(gateway.index().state.runs_on.is_empty());

    let mut but_gpus = DeviceScope::EVERY;
    but_gpus.turn_tag("gpu", false);
    runs_on(but_gpus).unwrap();
    worker.comes_back(gateway);
    Worker::joins(gateway, 4);
    assert!(worker.wasnt_asked(is_state), "it may be one with a GPU");
    worker.reports(gateway, says_hello(&["gpu"]));
    worker.is_asked(hears(false, false)).await;
}

#[tokio::test]
async fn a_device_that_doesnt_know_commands_keeps_the_rest_of_one_that_got_one() {
    let its = Office::offering(toy(&json!({}), "1"));
    let gateway = &its.bench.gateway;
    let mut worker = Worker::joins(gateway, 2);
    let before = reaching("https://mcp.toy.dev/mcp", "org:read");
    its.has(with_a_command(before.clone(), "1.2.3"));
    let kept = gateway.index().state.extensions[TOY].clone();
    let hears = |commands: usize| {
        let kept = kept.clone();
        let account = ours_in(&before.manifest).unwrap().account;
        move |what: &GatewayRequest| {
            let GatewayRequest::State(order) = what else {
                return false;
            };
            let Some(its) = order.state.extensions.get(TOY) else {
                return false;
            };
            let is_whole = its.package().unwrap().mark() == its.mark;
            let has_the_rest = its.service == kept.service && its.account() == account;
            order.state.has_on(TOY)
                && (is_whole && has_the_rest && its.installation == kept.installation)
                && its.commands().len() == commands
        }
    };
    let from_before = Links {
        knows_extensions: 2,
        ..Links::OURS
    };
    worker.comes_back_as(gateway, from_before);
    worker.is_asked(hears(0)).await;
    worker.comes_back(gateway);
    worker.is_asked(hears(1)).await;
}

#[test]
fn another_command_is_more_than_it_had() {
    let before = reaching("https://mcp.toy.dev/mcp", "org:read");
    let [one, two] = ["1.2.3", "1.2.4"].map(|version| with_a_command(before.clone(), version));
    let allows = |had: &Package, new: &Package| {
        let [had, new] = [had, new].map(InstalledExtension::without_files);
        RequestedPermissions::allows_update(TOY, &had, &new)
    };
    assert!(allows(&one, &one) && allows(&one, &before));
    assert!(!allows(&before, &one) && !allows(&one, &two));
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
        let sql = format!("UPDATE settings SET json = {change} WHERE id = ?1");
        assert_eq!(database.execute(&sql, [TOY]).unwrap(), 1);
    };
    row("json_set(json, '$.off', 'from a newer meh')");
    let older = its.bench.opened_again();
    assert!(!older.index().state.extensions.contains_key(TOY));
    older.set(project(ProjectId::made_at(1), "api")).unwrap();
    drop(older);
    row("json_set(json, '$.off', json('false'))");
    let newer = its.bench.opened_again();
    let mark = newer.index().state.extensions[TOY].mark.clone();
    let mut core = newer.core();
    assert_eq!(core.view().mine::<State>().packages[&mark].package, package);
}

#[test]
fn what_meh_offers_can_be_read_and_kept() {
    let all = offers::all();
    assert!(!all.is_empty());
    for offer in all {
        assert!(offer.package.fits(), "{}", offer.id);
        let shown = offer.shown(Yours::Nothing, API);
        let words = [&shown.name, &shown.icon, &shown.about];
        assert!(words.iter().all(|it| !it.is_empty()), "{shown:?}");
        assert!(shown.site.is_some() && shown.ours.is_object(), "{shown:?}");
        let said = serde_json::to_value(&shown).unwrap();
        let older = serde_json::to_value(offer.shown(Yours::Nothing, 1)).unwrap();
        for before in [
            "api",
            "scopes",
            "provider",
            "sends_threads",
            "on_device",
            "needs",
        ] {
            assert!(said.get(before).is_none(), "{before} in {said}");
            assert!(older.get(before).is_some(), "{before} in {older}");
        }
        offer.package.is_all_known().unwrap();
        assert_eq!(
            shown.runs,
            offer.package.program().unwrap().map(|it| it.words())
        );
    }
}

struct Shipping {
    bench: Bench,
}

impl Shipping {
    async fn started() -> Self {
        let bench = Bench::new();
        drop(tokio::spawn(bench.gateway.clone().works()));
        let its = Self { bench };
        meh_testing::until(async || its.kept(), Option::is_some).await;
        its
    }

    fn ships_for(&self, app: &str) -> String {
        self.ships(shipped_with(app))
    }

    fn ships(&self, shipped: Vec<Offer>) -> String {
        let its = shipped.iter().find(|offer| offer.id == SENTRY);
        let mark = its.unwrap().mark.clone();
        self.changes(|step| {
            step.change(|state: &mut State| state.shipped = shipped);
            Ok(())
        });
        self.changes(put_in);
        mark
    }

    fn changes(&self, change: impl FnOnce(&mut crate::Step) -> Result<()>) {
        let mut core = self.bench.gateway.core();
        core.save(While::ItsTheGateway, Keep::ForSure, change)
            .unwrap();
        follow(&mut core.view());
    }

    fn kept(&self) -> Option<InstalledExtension> {
        let state = self.bench.gateway.index().state;
        state.extensions.get(SENTRY).cloned()
    }

    async fn is_kept_as(&self, is_it: impl Fn(&InstalledExtension) -> bool) -> InstalledExtension {
        let kept = async || self.kept();
        let is_it = |kept: &Option<InstalledExtension>| kept.as_ref().is_some_and(&is_it);
        meh_testing::until(kept, is_it).await.unwrap()
    }
}

const SENTRY: &str = "sentry";

#[tokio::test]
async fn what_ships_with_meh_is_on_from_the_start_and_comes_back_after_its_removed() {
    let its = Shipping::started().await;
    let gateway = &its.bench.gateway;
    let state = gateway.index().state;
    assert!(state.has_on(SENTRY));
    let api = ProjectId::made_at(1);
    gateway.set(project(api, "api")).unwrap();
    let state = gateway.index().state;
    let served = meh_daemon_common::mcp_servers::servers_for_project(&state, api, vec![], None);
    assert!(served.is_empty(), "nobody signed in");

    let laptop = Laptop::joins(gateway);
    let caller = gateway.lets_in(laptop.id, &[Scope::Admin]).unwrap();
    let offered = async |id: &str| {
        let offers = get_offers(gateway.clone(), caller.clone(), GetOfferedExtensions::OURS).await;
        let mut offers = offers.unwrap().offers.into_iter();
        offers.find(|offer| offer.extension == id)
    };
    let removes = |id: &str| {
        let extension = id.to_owned();
        gateway.set(Change::RemoveExtension { extension }).unwrap();
    };
    let adds = async |offer: OfferedExtension| {
        let (extension, mark) = (offer.extension, offer.mark);
        let from = ExtensionFrom::Offer { extension, mark };
        let agrees_to = None;
        let asked = AddExtension { from, agrees_to };
        add_extension(gateway.clone(), caller.clone(), asked).await
    };
    let ours = ours_in(&gateway.index().state.extensions["codex"].manifest).unwrap();
    assert!(ours.agent.is_some());
    for id in [SENTRY, GITHUB, "codex", "openrouter", "files", "changes"] {
        assert_eq!(offered(id).await, None, "{id}");
        removes(id);
        assert!(!gateway.index().state.has_on(id), "{id}");
        let offer = offered(id).await.unwrap();
        assert_eq!(offer.yours, Yours::Nothing, "{id}");
        let ours = Ours::read(offer.ours.clone()).unwrap();
        assert_eq!(ours.agent.is_some(), id == "codex", "{id}");
        assert_eq!(ours.provider.is_some(), id == "openrouter", "{id}");
        adds(offer).await.unwrap();
        assert!(!gateway.index().state.extensions_off.contains(id), "{id}");
        assert_eq!(offered(id).await, None, "{id}");
    }

    removes(SENTRY);
    let mark = its.ships_for("c2");
    its.is_kept_as(|kept| kept.mark == mark).await;
    assert!(!gateway.index().state.has_on(SENTRY));
    let offer = offered(SENTRY).await.unwrap();
    assert_eq!(offer.mark, mark);
    adds(offer).await.unwrap();
    assert!(gateway.index().state.has_on(SENTRY));
}

#[tokio::test]
async fn one_that_ships_takes_the_place_of_yours_only_after_a_question() {
    let its = Shipping::started().await;
    let gateway = &its.bench.gateway;
    let extension = SENTRY.to_owned();
    gateway.set(Change::RemoveExtension { extension }).unwrap();
    let mut mine = toy(&json!({}), "mine");
    mine.manifest = mine
        .manifest
        .replace("\"name\":\"toy\"", "\"name\":\"sentry\"")
        .into();
    let laptop = Laptop::joins(gateway);
    let caller = || gateway.lets_in(laptop.id, &[Scope::Admin]).unwrap();
    let adds = async |from: ExtensionFrom, agrees_to: Option<String>| {
        let asked = AddExtension { from, agrees_to };
        add_extension(gateway.clone(), caller(), asked).await
    };
    adds(ExtensionFrom::Tried { package: mine }, None)
        .await
        .unwrap();
    let is_on = |id: &str| gateway.index().state.has_on(id);
    assert!(is_on("own:sentry") && !is_on(SENTRY));

    let list = requests::get_extensions(gateway.clone(), caller(), GetExtensions {}).await;
    let list = list.unwrap();
    let button = list.row(SENTRY).unwrap().button.clone().unwrap();
    assert!(button.asks.unwrap().title.starts_with("Replace"));
    let [asked] = button.does.adds() else {
        panic!("{:?}", button.does)
    };
    let from = asked.adds.from.clone();
    assert!(adds(from.clone(), None).await.is_err(), "nobody was asked");
    assert!(is_on("own:sentry") && !is_on(SENTRY));
    let agreed = asked.adds.agrees_to.clone();
    assert_eq!(adds(from, agreed).await.unwrap(), None);
    assert!(!is_on("own:sentry") && is_on(SENTRY));
}

#[tokio::test]
async fn what_ships_is_kept_current_also_with_updates_off_but_a_newer_one_stays() {
    let its = Shipping::started().await;
    let gateway = &its.bench.gateway;
    gateway.set(Change::AutomaticUpdates { on: false }).unwrap();
    let installation = || {
        let state = gateway.index().state;
        state.installation(SENTRY).map(|its| its.to_string())
    };
    let first = installation();
    for app in ["", "c1", "c2"] {
        let mark = its.ships_for(app);
        its.is_kept_as(|kept| kept.mark == mark).await;
        assert_eq!(installation(), first);
    }

    let newer = Some("999.0.0".to_owned());
    its.changes(|step| {
        step.edit(|state| {
            state.extensions.get_mut(SENTRY).unwrap().release = newer;
            Ok(())
        })
    });
    its.ships_for("c3");
    let mut core = gateway.core();
    assert!(updating::is_all_there(&core.view()));
}

fn shipped_with(app: &str) -> Vec<Offer> {
    let sentry = app.to_owned();
    shipped::all(&Apps {
        sentry,
        ..Apps::default()
    })
}

#[test]
fn a_device_that_doesnt_know_commands_never_hears_of_gh() {
    let mut all = shipped_with("c1").into_iter();
    let github = all.find(|offer| offer.id == GITHUB).unwrap().package;
    let hears = |knows: u32| {
        let kept = InstalledExtension::without_files(&github).with_files_of(&github);
        let mut state = shared::State::default();
        state.extensions.insert(GITHUB.to_owned(), kept);
        without_newer(&mut state, knows);
        let commands = state.extensions[GITHUB].commands();
        state.has_on(GITHUB) && commands.contains_key("gh")
    };
    assert_eq!([1, 2, 14, API].map(hears), [false, false, false, true]);
}

#[test]
fn a_device_or_app_from_before_agents_and_providers_never_hears_of_theirs() {
    let hears = |knows: u32| {
        let mut state = shared::State::default();
        for offer in shipped_with("c1") {
            state.extensions_off.insert(offer.id.clone());
            let kept = InstalledExtension::without_files(&offer.package);
            state.extensions.insert(offer.id, kept);
        }
        without_newer(&mut state, knows);
        let has = |id: &str| state.extensions.contains_key(id) || state.extensions_off.contains(id);
        let agents = Harness::IN_MEH.map(|of| has(of.slug()));
        (agents, has("openrouter"), has(GITHUB))
    };
    assert_eq!(hears(4), ([false; 3], false, true));
    assert_eq!(hears(API), ([true; 3], true, true));
}

#[test]
fn a_device_from_before_a_kind_of_api_keeps_an_agent_that_speaks_others_too() {
    let hears = |knows: u32| {
        let mut state = shared::State::default();
        for offer in shipped_with("c1") {
            let kept = InstalledExtension::without_files(&offer.package);
            let kept = kept.with_files_of(&offer.package);
            state.extensions.insert(offer.id, kept);
        }
        without_newer(&mut state, knows);
        let pi = &state.extensions["pi"];
        assert!(pi.is_an_agent() && pi.is_known_to(knows) && state.has_on("pi"));
        assert!(state.has_on("openrouter"));
        let speaks_it = pi.manifest.contains("pi_messages");
        (speaks_it, pi.provider().is_some())
    };
    assert_eq!(hears(SINCE_PI_MESSAGES - 1), (false, false));
    assert_eq!(hears(API), (true, true));
}

fn sentry_as(change: impl FnOnce(&mut Value)) -> Vec<Offer> {
    let mut all = shipped_with("c1").into_iter();
    let mut package = all.find(|offer| offer.id == SENTRY).unwrap().package;
    let mut manifest: Value = serde_json::from_str(&package.manifest).unwrap();
    change(&mut manifest["extensions"]["tools.meh"]);
    package.manifest = manifest.to_string().into();
    vec![Offer::shipped(package).unwrap()]
}

#[tokio::test]
async fn whoever_is_signed_in_to_sentry_gets_its_command_unasked_and_loses_nothing() {
    let (acme, bench) = Acme::opens().await;
    let its = Shipping { bench };
    let gateway = &its.bench.gateway;
    let id: ExtensionId = SENTRY.parse().unwrap();
    let before = its.ships(sentry_as(|ours| {
        let account = ours["account"].as_object_mut().unwrap();
        account.remove("commands");
    }));
    let is_kept = async |mark: &str| {
        let kept = its.is_kept_as(|kept| kept.mark == mark);
        acme.while_it_works(kept).await
    };
    assert_eq!(is_kept(&before).await.commands(), BTreeMap::new());
    acme.signs_in_to(id).await;
    its.changes(|step| {
        step.edit(|state| {
            let picked = Destination {
                installation: state.installation(SENTRY),
                signed_in_ms: state.accounts[&id].since_ms,
                label: "shop".to_owned(),
                value: Value::Null,
                dsn: "https://k@o1.ingest.us.sentry.io/42".to_owned(),
                since_ms: 1,
            };
            state.destinations.insert(id, picked);
            Ok(())
        })
    });
    let api = ProjectId::made_at(1);
    gateway.set(project(api, "api")).unwrap();
    let has = || {
        let state = gateway.index().state;
        let served = meh_daemon_common::mcp_servers::servers_for_project(&state, api, vec![], None);
        let token = gateway.with(|core| {
            let view = core.view();
            sign_ins::token(&view.index().state, view.secrets(), id.into())
        });
        (served, token, state.drawn_for(id), state.threads_go_to())
    };
    let had = has();
    assert_eq!((had.0.len(), had.1.is_some()), (1, true));
    assert!(had.2.is_some() && had.3.is_some());

    let newer = sentry_as(|ours| ours["account"]["commands"]["sentry"]["since"] = json!("99.0.0"));
    for (shipped, version) in [(shipped_with("c1"), None), (newer, Some("99.0.0"))] {
        let mark = its.ships(shipped);
        assert_eq!(has(), had, "nothing is missing until it's there");
        let commands = is_kept(&mark).await.commands();
        assert!(version.is_none_or(|it| commands[SENTRY].version() == it));
        assert_eq!(commands.len(), 1);
        assert_eq!(has(), had);
        for older in as_an_older_one_gets_it(gateway, 18) {
            let its = &older.extensions[SENTRY];
            assert!(its.is_known_to(18) && its.commands().len() == 1);
            assert_eq!(older.threads_go_to(), had.3, "the export stays on");
            assert_eq!(older.drawn_for(id), had.2);
        }
        let [older_device, _] = as_an_older_one_gets_it(gateway, KNOWN_TO_0_2_0);
        assert!(!older_device.has_on(SENTRY));
    }
}

#[tokio::test]
async fn a_server_that_an_older_meh_left_out_comes_back() {
    let its = Shipping::started().await;
    let had = its.kept().unwrap().service;
    assert!(had.is_some());
    its.changes(|step| {
        step.edit(|state| {
            state.extensions.get_mut(SENTRY).unwrap().service = None;
            Ok(())
        })
    });
    its.is_kept_as(|kept| kept.service == had).await;
}

#[tokio::test]
async fn the_program_of_one_kept_before_it_was_told_is_filled_in() {
    let its = Office::offering(toy(&json!({}), "1"));
    its.keeps(running(toy(&json!({}), "1"), "node"))
        .await
        .unwrap();
    let kept = || its.bench.gateway.index().state.extensions.get(TOY).cloned();
    let had = kept().unwrap();
    let is = Runs {
        name: "toy".to_owned(),
        command: "node".to_owned(),
    };
    assert_eq!(had.program, Some(is));
    let mut before = json!(had);
    assert_eq!(before["has_program"], json!(true), "0.2.0 reads it");
    before.as_object_mut().unwrap().remove("program");
    let before: InstalledExtension = serde_json::from_value(before).unwrap();
    its.bench
        .gateway
        .core()
        .save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.edit(|state| {
                state.extensions.insert(TOY.to_owned(), before);
                Ok(())
            })
        })
        .unwrap();
    let now = kept().unwrap();
    assert!(now.program.is_none() && now.runs_a_program());
    drop(tokio::spawn(its.bench.gateway.clone().works()));
    follow(&mut its.bench.gateway.core().view());
    let is_back = |now: &Option<InstalledExtension>| now.as_ref() == Some(&had);
    meh_testing::until(async || kept(), is_back).await;
}

#[tokio::test]
async fn one_that_only_a_newer_meh_can_read_is_put_back_after_going_back() {
    let its = Shipping::started().await;
    let ours = its.ships(shipped_with("c1"));
    for (field, value, is_put_back) in [
        ("name", json!("Sentry 2"), false),
        ("name", json!(["Sentry"]), true),
        ("api", json!(API + 1), true),
    ] {
        let newer = sentry_as(|ours| ours[field] = value);
        let newer = newer.into_iter().find(|offer| offer.id == SENTRY).unwrap();
        its.changes(|step| {
            step.edit(|state| {
                let kept = state.extensions.get_mut(SENTRY).unwrap();
                kept.manifest = newer.package.manifest.clone();
                (kept.mark, kept.release) = (newer.mark, Some("99.0.0".to_owned()));
                Ok(())
            })
        });
        its.changes(put_in);
        assert_eq!(its.kept().unwrap().mark == ours, is_put_back);
    }
}

#[tokio::test]
async fn nothing_waits_to_be_put_in_while_one_cant_be_read() {
    let its = Shipping::started().await;
    let database = rusqlite::Connection::open(its.bench.database()).unwrap();
    let sql = "UPDATE settings SET json = json_set(json, '$.off', 'of later') WHERE id = ?1";
    assert_eq!(database.execute(sql, [SENTRY]).unwrap(), 1);
    let older = its.bench.opened_again();
    assert!(!older.index().state.extensions.contains_key(SENTRY));
    assert!(updating::is_all_there(&older.core().view()));
}
