use super::*;
use crate::{
    gateway::{
        Gateway, Keep, While,
        base::board::Heard,
        bench::{Adds, Bench, Laptop, Worker, acme::Acme, at_once, summary},
        shared::{access::Caller, devices::raise},
    },
    now_ms,
};
use meh_link::{
    api::{
        AgentFailure, AgentVersion, NewestAgent, NextAgent, Report, Scope, WorkerInfo,
        connectors::{Act, ConnectorState, WayIn},
        extensions::{ExtensionOn, ExtensionState, RunsOn},
        members::Question,
        settings::Change,
        skill_sources::{Review, SkillSource, SourceSkill, ToReview},
        todos::PutOff,
        updates::{NewVersion, Of, Stage, Underway, Updates},
    },
    concern::Concern,
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
    shared::{AskedFor, GITHUB, SkillsFrom},
};
use meh_proto::{
    event::{Event, EventKind},
    extension::{ExtensionId, Fix},
    id::{ConnectorId, DeviceId, ProfileId, ProjectId, ThreadId},
    profile::{Account, Harness},
};
use tokio::sync::broadcast::Receiver;

const MINUTE_MS: u64 = 60 * 1000;

struct Home {
    bench: Bench,
    atlas: Worker,
    laptop: Laptop,
    claude: ProfileId,
}

impl Home {
    fn new() -> Self {
        let bench = Bench::new();
        let (atlas, laptop) = (
            Worker::joins(&bench.gateway, 2),
            Laptop::joins(&bench.gateway),
        );
        let claude = ProfileId::made_at(1);
        let account = Account::Subscription {
            email: None,
            plan: None,
            organization: None,
        };
        let harness = Harness::ClaudeCode;
        let id = claude;
        bench
            .gateway
            .set(Adds::Profile {
                id,
                harness,
                account,
            })
            .unwrap();
        let home = Self {
            bench,
            atlas,
            laptop,
            claude,
        };
        home.opens_its_app(&home.bench.gateway);
        home.is_signed_in(true);
        home
    }

    fn opens_its_app(&self, gateway: &Gateway) {
        gateway.core().view().devices_mut().opens(self.laptop.id);
    }

    fn info(&self, works: bool) -> WorkerInfo {
        let mut info = WorkerInfo::default();
        let its = &mut info.agents;
        its.own_sign_ins = Some([].into());
        match works {
            true => its.profiles.insert(self.claude),
            false => its.refused.insert(self.claude),
        };
        info
    }

    fn is_signed_in(&self, works: bool) {
        let info = self.info(works);
        self.atlas
            .reports(&self.bench.gateway, Report::Info { info });
    }

    fn a_thread_waits(&self, number: u64, at_ms: u64) {
        let mut waits = summary(self.claude);
        let text = "Sign in".into();
        let kinds = [
            EventKind::TurnStarted,
            EventKind::SignInNeeded { text, told: false },
        ];
        for kind in kinds {
            let seq = waits.seq + 1;
            waits.apply(&Event { seq, at_ms, kind }).unwrap();
        }
        let report = Report::Thread {
            thread: ThreadId::made_at(number),
            project: ProjectId::made_at(1),
            summary: Box::new(waits),
        };
        self.atlas.reports(&self.bench.gateway, report);
    }

    fn on_atlas(&self) -> SignInTo {
        SignInTo::Profile {
            profile: self.claude,
            on: Some(self.atlas.id),
        }
    }

    fn puts_off(&self, to: SignInTo) {
        let caller = self.caller(self.laptop.id, Scope::Operate);
        let asked = PutOff {
            what: What::SignIn(to),
        };
        let gateway = self.bench.gateway.clone();
        at_once(requests::put_off(gateway, caller, asked)).unwrap();
    }

    fn caller(&self, device: DeviceId, scope: Scope) -> Caller {
        self.bench.gateway.lets_in(device, &[scope]).unwrap()
    }
}

fn wanted(gateway: &Gateway) -> Vec<(SignInTo, bool)> {
    let all = gateway.index().todos.into_iter();
    all.filter_map(|its| Some((its.what.sign_in()?, its.is_put_off)))
        .collect()
}

fn rings(news: &mut Receiver<Heard>) -> Vec<SignInTo> {
    let told = std::iter::from_fn(|| news.try_recv().ok());
    told.filter_map(|(_, news)| match news {
        News::SignInAlert { to } => Some(to),
        News::Alert { thread, .. } => panic!("{thread} rang too"),
        _ => None,
    })
    .collect()
}

#[test]
fn an_account_rings_once_however_many_threads_wait_for_it() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    assert_eq!(wanted(gateway), []);
    let (_, mut news) = gateway.news();
    home.is_signed_in(false);
    home.a_thread_waits(1, now_ms());
    home.a_thread_waits(2, now_ms());
    assert_eq!(wanted(gateway), [(home.on_atlas(), false)]);
    assert!(gateway.index().notifications.unread.is_empty());
    gateway.tick(now_ms());
    assert_eq!(rings(&mut news), [], "it may come right back");
    gateway.tick(now_ms() + MINUTE_MS);
    assert_eq!(rings(&mut news), [home.on_atlas()]);
    gateway.tick(now_ms() + 2 * MINUTE_MS);
    assert_eq!(rings(&mut news), []);

    let since = gateway.index().todos[0].since_ms;
    let again = home.bench.opened_again();
    home.opens_its_app(&again);
    assert_eq!(wanted(&again), [], "nobody knows until atlas is back");
    let (link, _) = again.link(home.atlas.id);
    let (_, mut news) = again.news();
    let info = home.info(false);
    again
        .report(home.atlas.id, link, vec![Report::Info { info }])
        .unwrap();
    again.tick(now_ms() + 3 * MINUTE_MS);
    assert_eq!(rings(&mut news), [], "it rang before the restart");
    assert_eq!(again.index().todos[0].since_ms, since);
}

#[test]
fn a_kind_from_a_newer_mehd_doesnt_take_the_others_along() {
    let home = Home::new();
    home.is_signed_in(false);
    home.a_thread_waits(1, now_ms());
    home.puts_off(home.on_atlas());
    {
        let mut core = home.bench.gateway.core();
        let known = core.view().mine::<State>().known.clone();
        let mut rows = serde_json::to_value(Vec::from_iter(known)).unwrap();
        let newer = serde_json::json!([{ "from_the_future": 1 }, Told::default()]);
        rows.as_array_mut().unwrap().push(newer);
        core.store.keep(KeptKind::Todos, &ALL, Some(&rows)).unwrap();
    }
    let known = &home
        .bench
        .opened_again()
        .core()
        .view()
        .mine::<State>()
        .known
        .clone();
    assert!(known[&What::SignIn(home.on_atlas())].put_off_ms.is_some());
}

#[test]
fn what_was_put_off_is_quiet_until_another_thread_needs_it() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    home.is_signed_in(false);
    home.a_thread_waits(1, now_ms());
    home.puts_off(home.on_atlas());
    assert_eq!(wanted(gateway), [(home.on_atlas(), true)]);
    assert_eq!(wanted(&home.bench.opened_again()), []);
    let (_, mut news) = gateway.news();
    gateway.tick(now_ms() + MINUTE_MS);
    assert_eq!(rings(&mut news), []);
    home.a_thread_waits(2, now_ms() + MINUTE_MS);
    assert_eq!(wanted(gateway), [(home.on_atlas(), false)]);
    gateway.tick(now_ms() + MINUTE_MS);
    assert_eq!(rings(&mut news), [home.on_atlas()]);
}

#[test]
fn signing_in_ends_it_and_the_next_time_is_new() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    home.is_signed_in(false);
    home.puts_off(home.on_atlas());
    home.is_signed_in(true);
    assert_eq!(wanted(gateway), []);
    home.is_signed_in(false);
    assert_eq!(wanted(gateway), [(home.on_atlas(), false)]);
}

#[test]
fn a_device_that_is_off_is_left_out_and_not_forgotten() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    home.is_signed_in(false);
    home.puts_off(home.on_atlas());
    gateway.unlink(home.atlas.id, home.atlas.link);
    assert_eq!(wanted(gateway), []);
    let (link, _) = gateway.link(home.atlas.id);
    let info = home.info(false);
    gateway
        .report(home.atlas.id, link, vec![Report::Info { info }])
        .unwrap();
    assert_eq!(wanted(gateway), [(home.on_atlas(), true)]);
}

#[test]
fn a_connector_is_listed_while_it_needs_a_sign_in() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    let connector = ConnectorId::made_at(1);
    let is = |way_in: WayIn, can: &[Act]| {
        let state = ConnectorState {
            way_in,
            can: can.to_vec(),
            ..ConnectorState::default()
        };
        let state = Some(Box::new(state));
        let mut core = gateway.core();
        core.view().show(News::Connector { connector, state });
        follow(&mut core.view(), now_ms());
        drop(core);
        !wanted(gateway).is_empty()
    };
    let expired = WayIn::Expired { who: None };
    let may = [Act::SignIn];
    assert!(is(WayIn::NotSignedIn, &may));
    assert!(is(WayIn::SignedOut, &may));
    assert!(!is(WayIn::TurnedAway, &may), "it has no sign-in");
    assert!(!is(WayIn::Nothing, &may), "it works without one");
    assert!(!is(expired.clone(), &[]), "there's nothing you can do");
    assert!(is(expired, &may));
    let signed_in = WayIn::SignedIn {
        who: None,
        since_ms: None,
    };
    assert!(!is(signed_in.clone(), &[Act::SwitchAccount]));
    assert!(is(signed_in, &may), "it's no longer let in");
}

#[test]
fn an_extension_is_listed_like_a_connector_until_you_turn_it_off() {
    let home = Home::new();
    let is = |way_in: WayIn| {
        let state = ConnectorState {
            way_in,
            can: vec![Act::SignIn],
            ..ConnectorState::default()
        };
        home.shows(News::Service {
            extension: GITHUB.to_owned(),
            state: Some(Box::new(state)),
        });
        wanted(&home.bench.gateway).len()
    };
    assert_eq!(is(WayIn::NotSignedIn), 1);
    assert_eq!(is(WayIn::Expired { who: None }), 1);
    let extension = GITHUB.to_owned();
    let off = Change::TurnExtension {
        extension,
        on: false,
    };
    home.bench.gateway.set(off).unwrap();
    assert_eq!(is(WayIn::NotSignedIn), 0);
}

#[tokio::test]
async fn it_doesnt_ring_for_what_you_do_yourself_and_does_if_you_never_finish_signing_in() {
    let (acme, _bench) = Acme::opens().await;
    acme.signs_in_for(0).await;
    let rings = |minutes: u64| {
        let mut core = acme.gateway.core();
        let mut view = core.view();
        follow(&mut view, now_ms());
        to_ring(&view, now_ms() + minutes * MINUTE_MS)
    };
    let connector = acme.id.into();
    let what = What::SignIn(SignInTo::Connector { connector });
    assert_eq!(rings(1), [what]);
    acme.opens_the_sign_in_of(acme.id).await;
    assert_eq!(rings(1), []);
    assert_eq!(rings(11), [what]);

    acme.signs_in_for(9999).await;
    acme.signs_out().await;
    assert_eq!(rings(1), []);
    assert_eq!(wanted(&acme.gateway), [(what.sign_in().unwrap(), false)]);
}

fn others(gateway: &Gateway) -> Vec<(What, bool)> {
    let all = gateway.index().todos.into_iter();
    all.filter(|its| its.what.sign_in().is_none())
        .map(|its| (its.what, its.is_put_off))
        .collect()
}

impl Home {
    fn shows(&self, news: News) -> Vec<(What, bool)> {
        self.shows_at_once([news])
    }

    fn shows_at_once(&self, all: impl IntoIterator<Item = News>) -> Vec<(What, bool)> {
        let mut core = self.bench.gateway.core();
        all.into_iter().for_each(|news| core.view().show(news));
        follow(&mut core.view(), now_ms());
        drop(core);
        others(&self.bench.gateway)
    }

    fn asks_about(&self, about: &[Concern]) -> Vec<(What, bool)> {
        let index = self.bench.gateway.index();
        let ask = |about: &Concern| Question {
            device: self.atlas.id,
            about: *about,
            since_ms: 1,
            answers: vec![],
        };
        self.shows(News::State {
            state: Box::new(index.state),
            questions: about.iter().map(ask).collect(),
            may_answer: index.may_answer,
            views: index.views,
        })
    }

    fn puts_off_what(&self, by: DeviceId, what: What) -> Result<()> {
        let caller = self.caller(by, Scope::Operate);
        let gateway = self.bench.gateway.clone();
        at_once(requests::put_off(gateway, caller, PutOff { what }))
    }

    fn is_updating(&self, is: Stage) -> Vec<(What, bool)> {
        let of = Of::Device {
            device: self.atlas.id,
        };
        self.shows(News::Updates {
            updates: Updates::new(),
            underway: vec![Underway {
                of,
                is,
                version: None,
                installs: false,
            }],
            has_nightlies: false,
            can_share: false,
        })
    }

    fn about_atlas(&self, about: Concern) -> What {
        let device = self.atlas.id;
        What::Device { device, about }
    }
}

#[test]
fn a_device_that_needs_an_update_is_left_out_while_it_gets_one_and_says_if_it_failed() {
    let home = Home::new();
    let outdated = home.about_atlas(Concern::Outdated);
    let failed_update = home.atlas.id;
    assert_eq!(home.asks_about(&[Concern::Outdated]), [(outdated, false)]);
    assert_eq!(home.is_updating(Stage::Going), []);
    let failed_update = What::FailedUpdate { failed_update };
    assert_eq!(home.is_updating(Stage::Failed), [(failed_update, false)]);
    assert_eq!(home.is_updating(Stage::Done), [(outdated, false)]);
}

impl Home {
    fn agent_is(&self, version: &str, next: Option<NextAgent>) {
        let mut info = self.info(true);
        let name = Harness::ClaudeCode.name().to_owned();
        let its = AgentVersion {
            version: version.into(),
            next,
            is_given: false,
        };
        info.agents.installed = vec![name.clone()];
        info.agents.versions = [(name, its)].into();
        self.atlas
            .reports(&self.bench.gateway, Report::Info { info });
    }

    fn newest_agent_is(&self, version: &str) {
        let its = NewestAgent {
            version: version.into(),
            as_of_ms: 1,
            ..NewestAgent::default()
        };
        let newest_agents = [(Harness::ClaudeCode.name().to_owned(), its)].into();
        let mut core = self.bench.gateway.core();
        core.view().show(News::NewestAgents { newest_agents });
    }

    fn after(&self, ms: u64) -> Vec<(What, bool)> {
        follow(&mut self.bench.gateway.core().view(), now_ms() + ms);
        others(&self.bench.gateway)
    }
}

#[test]
fn an_agent_that_doesnt_update_shows_after_a_day_of_trying_or_at_once_if_nobody_tries_again() {
    const HOUR: u64 = 60 * MINUTE_MS;
    let home = Home::new();
    let next = |problem: Option<&str>, is_asked| {
        Some(NextAgent {
            version: "2.1.360".into(),
            problem: problem.map(str::to_owned),
            is_asked,
            by_ms: None,
        })
    };
    let what = What::FailedAgent {
        failed_on: home.atlas.id,
        agent: Harness::ClaudeCode,
    };
    home.newest_agent_is("2.1.360");
    home.agent_is("2.1.350", next(Some("no network"), false));
    assert_eq!(home.after(23 * HOUR), []);
    home.agent_is("2.1.350", next(None, false));
    home.newest_agent_is("2.1.361");
    home.agent_is("2.1.350", next(Some("no network"), false));
    assert_eq!(home.after(23 * HOUR), []);
    let day = 25 * HOUR;
    assert_eq!(
        home.after(day),
        [(what, false)],
        "retries don't start it over"
    );
    home.agent_is("2.1.350", next(None, false));
    assert_eq!(home.after(day), [(what, false)], "it stays while meh tries");
    home.agent_is("2.1.350", next(None, true));
    assert_eq!(home.after(day), [], "somebody just asked");
    home.agent_is("2.1.350", next(Some("no network"), false));
    assert_eq!(home.after(day), [(what, false)]);
    home.puts_off_what(home.laptop.id, what).unwrap();
    assert_eq!(home.after(day), [(what, true)]);
    home.agent_is("2.1.361", None);
    assert_eq!(home.after(day), []);

    let change = Change::AutomaticUpdates { on: false };
    home.bench.gateway.set(change).unwrap();
    home.agent_is("2.1.350", next(Some("no network"), false));
    assert_eq!(home.after(0), [(what, false)]);
    home.agent_is("2.1.350", None);
    assert_eq!(home.after(0), [(what, false)], "its device restarted");
    home.puts_off_what(home.laptop.id, what).unwrap();
    home.agent_is("2.1.350", next(None, true));
    assert_eq!(home.after(0), []);
    home.agent_is("2.1.350", next(Some("no network"), false));
    assert_eq!(home.after(0), [(what, false)], "somebody asked again");
}

#[test]
fn how_long_an_agent_has_failed_outlasts_a_gateway_that_hasnt_looked_yet() {
    let home = Home::new();
    let agent = Harness::ClaudeCode;
    let failed_on = home.atlas.id;
    let what = What::FailedAgent { failed_on, agent };
    let fails = || {
        home.agent_is(
            "2.1.350",
            Some(NextAgent {
                version: "2.1.360".into(),
                problem: Some("no network".into()),
                ..NextAgent::default()
            }),
        );
    };
    let since = || {
        let mut core = home.bench.gateway.core();
        core.view().mine::<State>().known[&what].since_ms
    };
    home.newest_agent_is("2.1.360");
    fails();
    let first = since();
    let newest_agents = Default::default();
    let looks_first = News::NewestAgents { newest_agents };
    home.bench.gateway.core().view().show(looks_first);
    home.agent_is("2.1.350", None);
    home.after(60 * MINUTE_MS);
    home.newest_agent_is("2.1.360");
    fails();
    home.after(2 * 60 * MINUTE_MS);
    assert_eq!(since(), first);
}

#[test]
fn an_agent_too_old_for_meh_shows_too_unless_someone_gave_it() {
    let home = Home::new();
    let agent = Harness::ClaudeCode;
    let is_too_old = |is_given| {
        let mut info = home.info(true);
        let name = agent.name().to_owned();
        let failure = AgentFailure {
            why: "no network".into(),
            is_outdated: true,
            is_given,
        };
        info.agents.installing = Some(vec![name.clone()]);
        info.agents.failed_agents = Some([(name, failure)].into());
        home.atlas
            .reports(&home.bench.gateway, Report::Info { info });
        home.after(0);
        home.after(25 * 60 * MINUTE_MS)
    };
    let failed_on = home.atlas.id;
    let what = What::FailedAgent { failed_on, agent };
    assert_eq!(is_too_old(true), []);
    assert_eq!(is_too_old(false), [(what, false)]);
}

#[test]
fn one_someone_asked_for_shows_at_once_that_it_failed_and_goes_when_its_tried_again() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    let agent = Harness::Codex;
    let says = |why: Option<&str>, is_given, knows_wanted| {
        let mut info = home.info(true);
        info.agents.knows_wanted = knows_wanted;
        let name = agent.name().to_owned();
        let failure = |why: &str| AgentFailure {
            why: why.into(),
            is_outdated: false,
            is_given,
        };
        info.agents.installing = Some(vec![name.clone()]);
        let failed = why.map(|why| (name, failure(why)));
        info.agents.failed_agents = Some(failed.into_iter().collect());
        home.atlas.reports(gateway, Report::Info { info });
        others(gateway)
    };
    let is = |why, is_given| says(why, is_given, true);
    let failed_on = home.atlas.id;
    let what = What::FailedAgent { failed_on, agent };
    assert_eq!(is(Some("no network"), false), [], "nobody waits for it");
    let extension = agent.slug().to_owned();
    gateway.set(Change::WantAgent { extension }).unwrap();
    assert_eq!(is(Some("no network"), false), [(what, false)]);
    assert_eq!(is(None, false), []);
    assert_eq!(is(Some("no network"), false), [(what, false)]);
    assert_eq!(is(Some("no network"), true), [], "MEH_AGENTS decides");
    let older = says(Some("no network"), false, false);
    assert_eq!(older, [], "it can't be told to try again");
    assert_eq!(is(Some("no network"), false), [(what, false)]);
    let extension = agent.slug().to_owned();
    let off = Change::TurnExtension {
        extension,
        on: false,
    };
    gateway.set(off).unwrap();
    assert_eq!(others(gateway), [], "it was removed");
}

#[test]
fn an_update_that_was_put_off_stays_so_while_it_goes_on_or_fails() {
    let home = Home::new();
    let outdated = home.about_atlas(Concern::Outdated);
    home.asks_about(&[Concern::Outdated]);
    home.puts_off_what(home.laptop.id, outdated).unwrap();
    home.is_updating(Stage::Going);
    home.is_updating(Stage::Failed);
    assert_eq!(home.is_updating(Stage::Done), [(outdated, true)]);
}

#[test]
fn a_failed_update_that_was_put_off_stays_so_when_its_device_comes_back() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    let mut info = home.info(true);
    info.update.next = Some(NewVersion {
        version: "9.0.0".into(),
        rolled_back: Some("it didn't start".into()),
        ..NewVersion::default()
    });
    let report = |link| {
        let info = info.clone();
        let said = gateway.report(home.atlas.id, link, vec![Report::Info { info }]);
        said.unwrap();
    };
    report(home.atlas.link);
    let failed_update = home.atlas.id;
    let what = What::FailedUpdate { failed_update };
    assert_eq!(others(gateway), [(what, false)]);
    home.puts_off_what(home.laptop.id, what).unwrap();
    gateway.unlink(home.atlas.id, home.atlas.link);
    assert_eq!(others(gateway), [], "nobody can try again now");
    report(gateway.link(home.atlas.id).0);
    assert_eq!(others(gateway), [(what, true)]);
}

#[test]
fn whats_put_off_stays_so_until_its_over_and_a_copied_key_never_is() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    let (joined, copied) = (
        home.about_atlas(Concern::Joined),
        home.about_atlas(Concern::CopiedKey),
    );
    let both = [Concern::Joined, Concern::CopiedKey];
    assert_eq!(home.asks_about(&both).len(), 2);
    let (_, mut news) = gateway.news();
    home.puts_off_what(home.laptop.id, joined).unwrap();
    home.puts_off_what(home.laptop.id, copied).unwrap();
    let mut shown = home.asks_about(&both);
    shown.sort();
    assert_eq!(shown, [(joined, true), (copied, false)]);
    gateway.tick(now_ms() + MINUTE_MS);
    assert_eq!(rings(&mut news), [], "only a sign-in rings");
    home.asks_about(&[]);
    assert_eq!(home.asks_about(&[Concern::Joined]), [(joined, false)]);
}

#[test]
fn a_device_in_doubt_cant_put_off_what_you_should_know_about_devices() {
    let home = Home::new();
    let own = home.laptop.id;
    let raised = home.bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            raise(step, own, Concern::Joined)
        })
    });
    raised.unwrap();
    let joined = What::Device {
        device: own,
        about: Concern::Joined,
    };
    assert_eq!(others(&home.bench.gateway), [(joined, false)]);
    home.puts_off_what(own, joined).unwrap_err();
    assert_eq!(others(&home.bench.gateway), [(joined, false)]);
}

#[test]
fn an_extension_is_listed_while_it_needs_setup_and_stays_while_its_checked_again() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    let extension: ExtensionId = GITHUB.parse().unwrap();
    let what = What::Extension { extension };
    let is = |on: ExtensionOn, lacks: Option<&str>| {
        let state = Some(ExtensionState {
            on: [(home.atlas.id, on.into())].into(),
            works_nowhere: lacks.map(str::to_owned),
            needs_setup: lacks.is_some(),
            ..ExtensionState::default()
        });
        let extension = extension.to_string();
        home.shows(News::ExtensionIs { extension, state })
    };
    let lacks = || ExtensionOn::Lacks {
        what: "KVM".into(),
        fix: Fix::default(),
    };
    assert!(gateway.index().state.has_on(GITHUB));
    assert_eq!(is(lacks(), Some("KVM")), [(what, false)]);
    home.puts_off_what(home.laptop.id, what).unwrap();
    assert_eq!(is(ExtensionOn::Checking, None), [(what, true)]);
    assert_eq!(is(lacks(), Some("KVM")), [(what, true)]);
    assert_eq!(is(ExtensionOn::READY, None), []);
    assert_eq!(is(lacks(), Some("KVM")), [(what, false)]);
    assert_eq!(is(ExtensionOn::NotChosen, None), []);
}

#[test]
fn an_extension_thats_ready_elsewhere_is_listed_only_for_a_device_picked_by_name() {
    let home = Home::new();
    let extension: ExtensionId = GITHUB.parse().unwrap();
    let what = What::Extension { extension };
    let (atlas, laptop) = (home.atlas.id, home.laptop.id);
    let is = |on: ExtensionOn, runs_on: RunsOn, needs_setup: bool| {
        let index = home.bench.gateway.index();
        let mut state = Box::new(index.state);
        state.runs_on.insert(GITHUB.to_owned(), runs_on.clone());
        let picked = News::State {
            state,
            questions: vec![],
            may_answer: index.may_answer,
            views: None,
        };
        let state = Some(ExtensionState {
            on: [(atlas, on.into()), (laptop, ExtensionOn::READY.into())].into(),
            needs_setup,
            runs_on: Some(runs_on),
            ..ExtensionState::default()
        });
        let extension = extension.to_string();
        home.shows_at_once([picked, News::ExtensionIs { extension, state }])
    };
    let lacks = || ExtensionOn::Lacks {
        what: "KVM".into(),
        fix: Fix::default(),
    };
    let both = || RunsOn::only([atlas, laptop]);
    assert_eq!(is(lacks(), RunsOn::EVERY, false), []);
    assert_eq!(is(lacks(), both(), true), [(what, false)]);
    assert_eq!(is(ExtensionOn::Checking, both(), false), [(what, false)]);
    let only_the_laptop = RunsOn::only([laptop]);
    assert_eq!(is(ExtensionOn::NotChosen, only_the_laptop, false), []);
}

fn one_with(id: &str, review: Option<Review>) -> SourceSkill {
    SourceSkill {
        id: id.to_owned(),
        name: id.to_owned(),
        review,
        ..SourceSkill::default()
    }
}

#[test]
fn a_source_of_skills_is_listed_while_it_needs_a_review() {
    let home = Home::new();
    let from = SkillsFrom::Connector(ConnectorId::made_at(1).into());
    let what = What::Skills {
        skills_from: from.as_mark(),
    };
    let needs = |review: Option<Review>, waits_since_ms: u64| {
        let source = SkillSource {
            from: from.clone(),
            name: "Tracker".into(),
            is_trusted: false,
            takes_all: false,
            skills: vec![one_with("triage", review.clone())],
            has_more: false,
            review: review.map(|is| ToReview {
                is,
                first: "triage".into(),
                count: 1,
            }),
            waits_since_ms,
            lacks_its_account: false,
        };
        let sources = vec![source];
        home.shows(News::SkillSources { sources })
    };
    let changed = || Some(Review::HasChanged);
    assert_eq!(needs(None, 0), []);
    assert_eq!(needs(changed(), 1), [(what, false)]);
    home.puts_off_what(home.laptop.id, what).unwrap();
    assert_eq!(needs(changed(), 1), [(what, true)]);
    let later = now_ms() + MINUTE_MS;
    let another = needs(changed(), later);
    assert_eq!(another, [(what, false)], "you haven't seen that one");
    assert_eq!(needs(None, later), []);
}

#[test]
fn a_skill_an_agent_wants_is_listed_until_somebody_answers_and_never_again() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    let repository = "acme/skills".to_owned();
    let adds = Change::AddSkills {
        repository: repository.clone(),
        group: None,
    };
    gateway.set(adds).unwrap();
    let from = SkillsFrom::Repository(repository);
    let what = What::Skills {
        skills_from: from.as_mark(),
    };
    let asks = |which: &str| {
        let mut core = gateway.core();
        let asked = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let now_ms = step.now_ms();
            step.edit(|state| Ok(state.asks_for_skill(from.clone(), which, now_ms)))
        });
        asked.unwrap()
    };
    let is_wanted = |which: &str| {
        let wanted = gateway.index().state;
        let review = wanted.wanted_skills().find_map(|(_, id, asked)| {
            let since_ms = asked.at_ms;
            (id == which).then_some(Review::Wanted { since_ms })
        });
        let source = SkillSource {
            from: from.clone(),
            name: "Acme/skills".into(),
            is_trusted: false,
            takes_all: false,
            skills: vec![one_with(which, review.clone())],
            has_more: false,
            review: review.map(|is| ToReview {
                is,
                first: which.to_owned(),
                count: 1,
            }),
            waits_since_ms: 0,
            lacks_its_account: false,
        };
        let sources = vec![source];
        home.shows(News::SkillSources { sources })
    };
    assert_eq!(is_wanted("ship"), []);
    assert_eq!(asks("ship"), AskedFor::TheFirstTime);
    assert_eq!(is_wanted("ship"), [(what, false)]);
    home.puts_off_what(home.laptop.id, what).unwrap();
    assert_eq!(is_wanted("ship"), []);
    assert_eq!(asks("ship"), AskedFor::Before);
    assert_eq!(is_wanted("ship"), []);
    assert_eq!(asks("test"), AskedFor::TheFirstTime);
    assert_eq!(is_wanted("test"), [(what, false)], "that's another");
}

#[test]
fn a_phone_signs_in_to_what_is_there_and_adds_nothing() {
    let home = Home::new();
    let phone = DeviceId::made_at(8);
    let device = Introduction {
        id: phone,
        key: DeviceKey::generate().public(),
        name: "phone".into(),
        kind: DeviceKind::Phone,
    };
    home.bench.gateway.set(Adds::Device { device }).unwrap();
    use meh_link::api::{Endpoint, connectors as api};
    let may = |scope| home.bench.gateway.lets_in(phone, &[scope]).is_ok();
    assert!(may(<api::StartSignIn as Endpoint>::SCOPE));
    assert!(may(<api::FinishSignIn as Endpoint>::SCOPE));
    assert!(may(<PutOff as Endpoint>::SCOPE));
    assert!(!may(<api::AddConnector as Endpoint>::SCOPE));
    assert!(!may(<api::RemoveConnector as Endpoint>::SCOPE));
    assert!(!may(<api::SignOut as Endpoint>::SCOPE));
}
