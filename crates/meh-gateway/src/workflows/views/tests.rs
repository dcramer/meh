mod artifact;
mod cache;
mod clicking;
mod html_page;
mod resources;
mod settings;
mod trying;
mod unread;
mod waiting;

use super::{
    super::for_agents::{self, AgentGateway},
    context::may_see_trials,
    render::{get_panels, look_at_page, look_at_panel, look_at_settings, turns},
    watch::wait_for_views,
};
use crate::{
    Gateway, GatewayError, Result,
    shared::access::{Asker, Caller, WorkerCaller},
    test_harness::{
        Adds, Bench, Laptop, Worker,
        acme::{Acme, package},
        joins, project, summary,
    },
};
use meh_link::{
    api::{
        GatewayEnvelope, GatewayRequest, Report, Scope, ThreadCommand, ThreadRequest, WorkerInfo,
        gateway_rpc,
        settings::Change,
        thread_rpc,
        views::{
            GetPanels, LookAtPage, LookAtPanel, LookAtSettings, Looked, OnScreen, PageOf, Saw,
            WaitForViews, What as Shows,
        },
        worker_rpc,
    },
    pairing::DeviceKind,
};
use meh_proto::{
    event::{Event, EventKind},
    extension::Package,
    folder::{Found, Look, Seen, Watched},
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    pr::PULL_REQUEST_PANEL,
    profile::{Account, Harness},
    thread::ActivityLog,
    ui::{Shown, TERMINAL_PANEL, Tab, View},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::watch, task::JoinHandle};
use tracing::Instrument as _;

const TOY: &str = "own:toy";

type Meanwhile = (fn(&Look) -> bool, Box<dyn FnOnce() + Send>);

#[derive(Default)]
struct There {
    files: BTreeMap<String, String>,
    trails: BTreeMap<ThreadId, ActivityLog>,
    acted: Vec<Value>,
    looked: Vec<Look>,
    is_gone: bool,
    is_cut_off: bool,
    watching: usize,
    has_stopped: bool,
    saved: watch::Sender<()>,
    while_it_looks_at: Option<Meanwhile>,
}

struct Desk {
    bench: Bench,
    gateway: Gateway,
    laptop: Laptop,
    phone: DeviceId,
    worker: (DeviceId, u64),
    thread: ThreadId,
    there: Arc<Mutex<There>>,
}

impl There {
    fn finds(&self, look: &Look) -> Seen {
        let found = match look {
            _ if self.is_gone => Found::Gone,
            Look::Read { path } => match self.files.get(path) {
                Some(text) => Found::Answer(json!({"text": text})),
                None => Found::Failed("no such file".to_owned()),
            },
            _ => Found::Failed("not here".to_owned()),
        };
        let stamp = json!(found).to_string();
        Seen { stamp, found }
    }
}

fn is_different(there: &Mutex<There>, watched: &[Watched]) -> bool {
    let there = there.lock().unwrap();
    let mut all = watched.iter();
    all.any(|it| there.finds(&it.look).stamp != it.stamp)
}

fn toy(ours: &Value, code: &str) -> Package {
    let mut its = json!({"api": 11, "panel": {"name": "Toy", "icon": "box"}});
    let more = ours.as_object().unwrap().clone();
    its.as_object_mut().unwrap().extend(more);
    let manifest = json!({"name": "toy", "description": "", "extensions": {"tools.meh": its}});
    let code = format!(
        "import {{ extension, ui }} from \"meh\";\nlet draws = 0;\nexport default extension({{ panel: {{ {code} }} }});"
    );
    Package::new(manifest.to_string(), code)
}

fn acting(code: &str, change: impl FnOnce(&mut Value)) -> Package {
    let its = package(change);
    let mut manifest: Value = serde_json::from_str(&its.manifest).unwrap();
    manifest["description"] = json!("");
    Package::new(manifest.to_string(), code)
}

fn answers(there: &Mutex<There>, asked: ThreadRequest) -> Value {
    match asked {
        ThreadRequest::LookInFolder(thread_rpc::LookInFolder { look }) => {
            let mut its = there.lock().unwrap();
            its.looked.push(look.clone());
            let does = its.while_it_looks_at.take_if(|(is_it, _)| is_it(&look));
            drop(its);
            does.into_iter().for_each(|(_, does)| does());
            json!(there.lock().unwrap().finds(&look))
        }
        ThreadRequest::Panels(_) => json!([PULL_REQUEST_PANEL, TERMINAL_PANEL].map(|id| Tab {
            id: id.to_owned(),
            name: id.to_owned(),
            ..Tab::default()
        })),
        ThreadRequest::Panel(thread_rpc::Panel { action, .. }) => {
            let mut there = there.lock().unwrap();
            there.acted.push(action);
            if there.is_cut_off {
                return Value::Null;
            }
            let view = View::nothing("Pull request");
            json!(Shown { view, toast: None })
        }
        ThreadRequest::ThreadCommand(ThreadCommand::StopTrying) => {
            there.lock().unwrap().has_stopped = true;
            Value::Null
        }
        other => panic!("nobody asks a device for {other:?} to look"),
    }
}

impl Desk {
    fn with(package: Package) -> Self {
        Self::on(package, |gateway| Worker::joins(gateway, 2))
    }

    fn on_the_gateway(package: Package) -> Self {
        Self::on(package, |gateway| {
            let id = gateway.id();
            let (link, orders) = gateway.link(id);
            Worker { id, link, orders }
        })
    }

    fn on(package: Package, joins_as: impl FnOnce(&Gateway) -> Worker) -> Self {
        let bench = Bench::new();
        let gateway = bench.gateway.clone();
        let Worker {
            id,
            link,
            mut orders,
        } = joins_as(&gateway);
        let laptop = Laptop::joins(&gateway);
        let phone = joins(&gateway, 8, "phone", DeviceKind::Phone);
        let its = ProjectId::made_at(1);
        gateway.set(project(its, "api")).unwrap();
        let remote = Some("github.com/acme/api".to_owned());
        gateway.set(Adds::Remote { id: its, remote }).unwrap();
        let profile = ProfileId::made_at(1);
        let account = Account::Subscription {
            email: None,
            plan: None,
            organization: None,
        };
        let claude = Adds::Profile {
            id: profile,
            harness: Harness::ClaudeCode,
            account,
        };
        gateway.set(claude).unwrap();
        let mut info = WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        };
        info.agents.profiles.insert(profile);
        info.agents.own_sign_ins = Some(BTreeMap::new());
        gateway
            .report(id, link, vec![Report::Info { info }])
            .unwrap();
        let thread = ThreadId::made_at(1);
        let listed = Report::Thread {
            thread,
            target: its.into(),
            summary: Box::new(summary(profile)),
        };
        gateway.report(id, link, vec![listed]).unwrap();
        let there = Arc::<Mutex<There>>::default();
        let (its, known) = (gateway.clone(), there.clone());
        tokio::spawn(async move {
            while let Some(GatewayEnvelope {
                id: order, what, ..
            }) = orders.recv().await
            {
                if let GatewayRequest::Trail(gateway_rpc::Trail { thread }) = what {
                    let trail = known.lock().unwrap().trails.get(&thread).cloned();
                    let result = Ok(json!(trail.unwrap_or_default()));
                    let _ = its.report(id, link, vec![Report::Answer { order, result }]);
                    continue;
                }
                if let GatewayRequest::Thread(gateway_rpc::Thread { command, .. }) = what {
                    if let ThreadRequest::WatchFolder(thread_rpc::WatchFolder { watched }) = command
                    {
                        let (its, known) = (its.clone(), known.clone());
                        known.lock().unwrap().watching += 1;
                        let mut saved = known.lock().unwrap().saved.subscribe();
                        tokio::spawn(async move {
                            while !is_different(&known, &watched) {
                                saved.changed().await.unwrap();
                            }
                            let result = Ok(json!(true));
                            let _ = its.report(id, link, vec![Report::Answer { order, result }]);
                        });
                        continue;
                    }
                    let result = Ok(answers(&known, command));
                    if known.lock().unwrap().is_cut_off {
                        its.unlink(id, link);
                        return;
                    }
                    let _ = its.report(id, link, vec![Report::Answer { order, result }]);
                }
            }
        });
        let desk = Self {
            bench,
            gateway,
            laptop,
            phone,
            worker: (id, link),
            thread,
            there,
        };
        desk.keeps(package);
        desk
    }

    fn keeps(&self, package: Package) {
        self.gateway.keeps(TOY, package);
    }

    fn has(&self, path: &str, text: &str) {
        let mut there = self.there.lock().unwrap();
        there.files.insert(path.to_owned(), text.to_owned());
        there.saved.send_replace(());
    }

    fn as_its_worker(&self) -> WorkerCaller {
        self.gateway.admits_worker(self.worker.0).unwrap()
    }

    fn on_the_laptop(&self) -> Caller {
        self.gateway
            .lets_in(self.laptop.id, &[Scope::Read])
            .unwrap()
    }

    fn on_the_phone(&self) -> Caller {
        self.gateway.lets_in(self.phone, &[Scope::Read]).unwrap()
    }

    async fn looks_by(&self, caller: Caller, panel: &str, at: Value) -> Result<Looked> {
        let asked = LookAtPanel {
            thread: self.thread,
            panel: panel.to_owned(),
            at: Some(at),
            page_hash: None,
            supports_prompt: false,
            supports_copy: false,
        };
        meh_testing::soon(look_at_panel(self.gateway.clone(), caller, asked)).await
    }

    async fn looks(&self) -> Result<Looked> {
        self.looks_by(self.on_the_laptop(), TOY, Value::Null).await
    }

    async fn says(&self) -> String {
        says(self.looks().await.unwrap())
    }

    async fn tabs(&self, caller: Caller, only: Option<&str>) -> Vec<String> {
        let asked = GetPanels {
            thread: self.thread,
            only: only.map(str::to_owned),
        };
        let panels = meh_testing::soon(get_panels(self.gateway.clone(), caller, asked)).await;
        let tabs = panels.unwrap().tabs.into_iter();
        tabs.map(|tab| tab.id).collect()
    }
}

fn says(looked: Looked) -> String {
    match looked.is {
        Saw::View(view) => view.to_plain_text(),
        Saw::Failed(why) => format!("failed: {why}"),
    }
}

impl Desk {
    fn panel(&self, panel: &str, looked: &Looked) -> OnScreen {
        let asked = LookAtPanel {
            thread: self.thread,
            panel: panel.to_owned(),
            at: Some(Value::Null),
            page_hash: None,
            supports_prompt: false,
            supports_copy: false,
        };
        OnScreen {
            what: Shows::Panel(asked),
            as_of: looked.as_of.clone(),
        }
    }

    async fn the_tabs(&self, by: Caller, only: Option<&str>) -> OnScreen {
        let asked = GetPanels {
            thread: self.thread,
            only: only.map(str::to_owned),
        };
        let panels = get_panels(self.gateway.clone(), by, asked.clone()).await;
        OnScreen {
            what: Shows::Panels(asked),
            as_of: panels.unwrap().as_of,
        }
    }

    fn begins(&self, by: Caller, views: &[OnScreen]) -> JoinHandle<Result<Vec<usize>>> {
        let views = views.to_vec();
        tokio::spawn(wait_for_views(
            self.gateway.clone(),
            by,
            WaitForViews { views },
        ))
    }

    async fn waits(&self, by: Caller, views: &[OnScreen]) -> Result<Vec<usize>> {
        meh_testing::soon(self.begins(by, views)).await.unwrap()
    }

    async fn still_waits(&self, by: Caller, views: &[OnScreen]) -> bool {
        let waited = meh_testing::quickly(self.begins(by, views)).await;
        waited.unwrap().unwrap().is_empty()
    }

    fn goes_on(&self, kinds: impl IntoIterator<Item = EventKind>) {
        let index = self.gateway.index();
        let listed = &index.threads[&self.thread];
        let mut summary = listed.summary.clone();
        for kind in kinds {
            let (seq, at_ms) = (summary.seq + 1, 0);
            summary.apply(&Event { seq, at_ms, kind }).unwrap();
        }
        let report = Report::Thread {
            thread: self.thread,
            target: listed.target.project().unwrap().into(),
            summary: Box::new(summary),
        };
        let (id, link) = self.worker;
        self.gateway.report(id, link, vec![report]).unwrap();
    }
}

const READS: &str =
    "async render(thread, at) { return ui.text((await thread.read(\"a\")).text ?? \"\"); }";

#[tokio::test(flavor = "multi_thread")]
async fn a_panel_reads_the_threads_files_and_as_of_is_of_what_it_read() {
    let desk = Desk::with(toy(
        &json!({"scopes": {"read": true}}),
        "async render(thread) { return ui.text(JSON.stringify(await thread.read(\"a\"))); }",
    ));
    desk.has("a", "one");
    let first = desk.looks().await.unwrap();
    let again = desk.looks().await.unwrap();
    assert_eq!(first, again);
    assert!(says(first.clone()).contains("one"));
    desk.has("a", "two");
    let changed = desk.looks().await.unwrap();
    assert_ne!(changed.as_of, first.as_of);
    assert_eq!(changed.from, first.from);
    desk.there.lock().unwrap().is_gone = true;
    assert_eq!(desk.says().await, View::no_folder().to_plain_text());
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_of_one_look_is_left_for_the_next() {
    let desk = Desk::with(toy(
        &json!({}),
        "render() { draws += 1; return ui.text(`${draws}`); }",
    ));
    assert_eq!(
        (desk.says().await, desk.says().await),
        ("1".into(), "1".into())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn what_breaks_in_it_is_said_and_it_may_do_nothing() {
    for (code, why) in [
        ("throw new Error(\"No luck\");", "No luck"),
        ("for (;;) {}", "too long"),
        (
            "await thread.send(\"Hi\"); return ui.text(\"Sent\");",
            "only a click",
        ),
        ("return 5;", "can't show"),
        ("return { view: \"terminal\", id: \"a\" };", "terminal"),
    ] {
        let code = format!("async render(thread) {{ {code} }}");
        let desk = Desk::with(toy(&json!({"scopes": {"say": true}}), &code));
        let said = desk.says().await;
        assert!(said.starts_with("failed: ") && said.contains(why), "{said}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_is_away_isnt_the_extensions_fault() {
    let desk = Desk::with(toy(&json!({"scopes": {"read": true}}), READS));
    desk.gateway.unlink(desk.worker.0, desk.worker.1);
    let error = desk.looks().await.unwrap_err();
    assert!(matches!(error, GatewayError::Offline(_)), "{error}");
    let asked = GetPanels {
        thread: desk.thread,
        only: None,
    };
    let panels = get_panels(desk.gateway.clone(), desk.on_the_laptop(), asked).await;
    let panels = panels.unwrap();
    assert!(panels.is_away && panels.tabs.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_look_by_one_that_was_removed_meanwhile_is_thrown_away() {
    let desk = Desk::with(toy(&json!({"scopes": {"read": true}}), READS));
    desk.has("a", "one");
    let gateway = desk.gateway.clone();
    let removes = move || {
        let extension = TOY.to_owned();
        gateway.set(Change::RemoveExtension { extension }).unwrap();
    };
    desk.there.lock().unwrap().while_it_looks_at = Some((|_| true, Box::new(removes)));
    let error = desk.looks().await.unwrap_err().to_string();
    assert!(error.contains("changed meanwhile"), "{error}");
    let error = desk.looks().await.unwrap_err().to_string();
    assert!(error.contains("shows nothing here"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_saved_between_two_reads_of_one_look_is_different_at_once() {
    let desk = Desk::with(toy(
        &json!({"scopes": {"read": true}}),
        "async render(thread) {
            const first = await thread.read(\"a\");
            await thread.read(\"b\").catch(() => {});
            await thread.read(\"a\");
            return ui.text(first.text);
        }",
    ));
    desk.has("a", "one");
    let there = desk.there.clone();
    let saves = move || {
        let mut there = there.lock().unwrap();
        there.files.insert("a".to_owned(), "two".to_owned());
    };
    let is_b = |look: &Look| matches!(look, Look::Read { path } if path == "b");
    desk.there.lock().unwrap().while_it_looks_at = Some((is_b, Box::new(saves)));
    let looked = desk.looks().await.unwrap();
    assert_eq!(says(looked.clone()), "one");
    let on_screen = desk.panel(TOY, &looked);
    let waited = desk.waits(desk.on_the_laptop(), &[on_screen]).await;
    assert_eq!(waited.unwrap(), [0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_takes_long_leaves_room_for_the_others() {
    let gateway = Bench::new().gateway.clone();
    let slow = || turns(&gateway).for_a_look("slow");
    let held = [slow().await, slow().await];
    let waits = tokio::spawn(slow());
    let other = meh_testing::soon(turns(&gateway).for_a_look("other")).await;
    assert!(other.is_some() && !waits.is_finished());
    let click = meh_testing::soon(turns(&gateway).for_a_click()).await;
    assert!(click.is_some());
    drop((held, other));
    assert!(meh_testing::soon(waits).await.unwrap().is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_gets_no_more_on_the_gateways_own_device_than_on_another() {
    let package = || toy(&json!({}), "render() { return ui.text(\"Toy\"); }");
    for desk in [Desk::on_the_gateway(package()), Desk::with(package())] {
        let (thread, device) = (desk.thread, desk.worker.0);
        let reads = async |panel: &str| {
            let panel = panel.to_owned();
            let read = worker_rpc::ReadPanel { thread, panel }.into();
            meh_testing::soon(for_agents::answers(
                &AgentGateway::new(desk.gateway.clone(), device),
                read,
            ))
            .await
        };
        assert_eq!(reads(TOY).await.unwrap(), json!("Toy"));
        for own in [PULL_REQUEST_PANEL, "preview", "info"] {
            let refused = reads(own).await.expect_err(own);
            assert!(refused.words.contains("can't open that"), "{refused:?}");
        }
        assert_eq!(desk.there.lock().unwrap().acted, Vec::<Value>::new());

        let agent = Asker::from(desk.as_its_worker());
        let elses = Worker::joins(&desk.gateway, 3).id;
        let elses = Asker::from(desk.gateway.admits_worker(elses).unwrap());
        let own = desk.gateway.admits_worker(desk.gateway.id()).unwrap();
        desk.gateway.with(|core| {
            let view = core.view();
            for scope in [Scope::Read, Scope::Operate, Scope::Manage, Scope::Admin] {
                assert!(!agent.may(&view, scope), "{scope:?}");
            }
            assert!(may_see_trials(&view, &agent, thread));
            assert!(!may_see_trials(&view, &elses, thread));
            let is_its_own = desk.gateway.id() == device;
            assert_eq!(may_see_trials(&view, &own.into(), thread), is_its_own);
        });
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_look_at_mehs_own_does_nothing_there_and_a_phone_gets_none() {
    let desk = Desk::with(toy(&json!({}), "render() { return ui.text(\"Toy\"); }"));
    let merge = json!({"merge": {"commit": "abc"}});
    let laptop = || desk.on_the_laptop();
    let looked = desk.looks_by(laptop(), PULL_REQUEST_PANEL, merge.clone());
    assert!(says(looked.await.unwrap()).contains("Pull request"));
    assert_eq!(desk.there.lock().unwrap().acted, [Value::Null]);
    let terminal = desk.looks_by(laptop(), TERMINAL_PANEL, Value::Null).await;
    assert!(terminal.is_err());
    for own in [PULL_REQUEST_PANEL, TERMINAL_PANEL, "preview", "info"] {
        let looked = desk.looks_by(desk.on_the_phone(), own, merge.clone()).await;
        assert!(looked.is_err(), "{own}");
    }
    assert_eq!(desk.there.lock().unwrap().acted.len(), 1);
    let toy = desk.looks_by(desk.on_the_phone(), TOY, Value::Null).await;
    assert_eq!(says(toy.unwrap()), "Toy");
    assert_eq!(
        desk.tabs(laptop(), None).await,
        ["changes", PULL_REQUEST_PANEL, TERMINAL_PANEL, "files", TOY]
    );
    assert_eq!(desk.tabs(laptop(), Some(TOY)).await, [TOY]);
    assert_eq!(
        desk.tabs(desk.on_the_phone(), None).await,
        ["changes", "files", TOY]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_and_settings_know_the_account_and_nothing_of_the_one_before() {
    let (acme, _bench) = Acme::opens().await;
    let code = "import { extension, ui } from \"meh\";
        const shows = async ({ account, get }) => {
            if (!account.signed_in) return ui.text(\"Sign in\");
            const got = await get(\"https://acme.dev/things\");
            return ui.text(JSON.stringify(got));
        };
        export default extension({ settings: { render: shows }, page: { render: shows } });";
    acme.keeps(acting(code, |its| {
        its["page"] = json!({"name": "Things", "icon": "box", "of": "account"});
    }));
    let extension = acme.id;
    let settings = async || {
        let asked = LookAtSettings {
            extension,
            at: None,
            supports_copy: false,
        };
        let looked = look_at_settings(acme.gateway.clone(), acme.caller(), asked);
        meh_testing::soon(looked).await.unwrap()
    };
    let page = async || {
        let asked = LookAtPage {
            extension: extension.as_str().to_owned(),
            page: None,
            of: PageOf::Account,
            at: None,
            page_hash: None,
            supports_prompt: false,
            supports_destination: false,
            supports_copy: false,
            reload: false,
        };
        meh_testing::soon(look_at_page(acme.gateway.clone(), acme.caller(), asked)).await
    };
    let before = settings().await;
    assert_eq!(says(before.clone()), "Sign in");
    let why = page().await.unwrap_err().to_string();
    assert!(why.contains("sign in first"), "{why}");
    acme.signs_in().await;
    acme.says("https://acme.dev/things", 200, None, json!([7]));
    let after = settings().await;
    assert!(says(after.clone()).contains('7'), "{after:?}");
    assert!(says(page().await.unwrap()).contains('7'));
    assert_ne!((after.from, after.as_of), (before.from, before.as_of));

    acme.asked();
    acme.holds_its_answers();
    let asked = LookAtSettings {
        extension,
        at: None,
        supports_copy: false,
    };
    let looks = look_at_settings(acme.gateway.clone(), acme.caller(), asked);
    let looks = tokio::spawn(looks);
    acme.is_asked_for("https://acme.dev/things").await;
    acme.signs_in().await;
    acme.answers_again();
    let of_the_one_before = meh_testing::soon(looks).await.unwrap().unwrap_err();
    let why = of_the_one_before.to_string();
    assert!(why.contains("changed meanwhile"), "{why}");
}

#[test]
fn a_trace_of_a_threads_tabs_says_what_they_waited_for() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut thread = String::new();
    let spans = meh_telemetry::testing::spans(false, || {
        let asked = tracing::info_span!("asked", sentry.name = "asked");
        let tabs = async {
            let desk = Desk::with(toy(&json!({}), "render: () => ui.nothing(\"a\", \"b\")"));
            (desk.thread, desk.tabs(desk.on_the_laptop(), None).await)
        };
        let (its, tabs) = runtime.block_on(tabs.instrument(asked));
        assert!(tabs.contains(&TOY.to_owned()));
        thread = its.to_string();
    });
    let whole = spans.iter().find(|span| span.name == "asked").unwrap();
    for (name, op) in [
        ("thread/panels", "rpc.client"),
        ("wait for a turn", "meh.step"),
        ("run an extension", "meh.step"),
    ] {
        let its = spans.iter().find(|span| span.name == name);
        let its = its.unwrap_or_else(|| panic!("{name} isn't in {spans:?}"));
        assert_eq!((its.parent, &*its.op), (Some(whole.id), op), "{name}");
        assert!(its.ended.is_some(), "{name}");
        let said = format!("{its:?}");
        assert!(!said.contains(TOY) && !said.contains(&thread), "{said}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn multi_page_look_validates_page_declaration_and_renders_each_page() {
    let (acme, _bench) = Acme::opens().await;
    let project_id = ProjectId::made_at(42);
    acme.gateway.set(project(project_id, "shop")).unwrap();
    let project = project_id;
    let manifest = json!({
        "name": "acme",
        "description": "Acme",
        "extensions": {"tools.meh": {
            "api": 19,
            "name": "Acme",
            "icon": "box",
            "account": {
                "authorize": "https://acme.dev/authorize",
                "token": "https://acme.dev/token",
                "client": "c",
                "hosts": {"acme.dev": "Bearer"},
            },
            "page": {"name": "Issues", "of": "account"},
            "pages": {
                "traces": {"name": "Traces", "of": "account"},
                "board": {"name": "Board", "of": "project"},
            },
        }}
    })
    .to_string();
    let code = r#"import { extension, ui, type AccountPage, type Project } from "meh";
export default extension<AccountPage | Project>({
  page: {
    render(its: AccountPage) {
      return ui.text(`default:${its.account.signed_in}`);
    },
  },
  pages: {
    traces: {
      render(its: AccountPage) {
        return ui.text(`traces:${its.account.signed_in}`);
      },
    },
    board: {
      render(project: Project) {
        return ui.text(`board:${project.name}`);
      },
    },
  },
});"#;
    acme.keeps(Package::new(manifest, code));

    let extension = acme.id.as_str().to_owned();
    let traces: meh_proto::extension::PageId = "traces".parse().unwrap();
    let board: meh_proto::extension::PageId = "board".parse().unwrap();
    let missing: meh_proto::extension::PageId = "missing".parse().unwrap();

    for (page, of) in [
        (None, PageOf::Project { project }),
        (Some(traces), PageOf::Project { project }),
        (Some(board), PageOf::Account),
        (Some(missing), PageOf::Account),
        (Some(missing), PageOf::Project { project }),
    ] {
        let asked = LookAtPage {
            extension: extension.clone(),
            page,
            of,
            at: None,
            page_hash: None,
            supports_prompt: false,
            supports_destination: false,
            supports_copy: false,
            reload: false,
        };
        let err = meh_testing::soon(look_at_page(acme.gateway.clone(), acme.caller(), asked))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("shows nothing here"), "{page:?} {of:?}: {err}");
    }

    let board_view = meh_testing::soon(look_at_page(
        acme.gateway.clone(),
        acme.caller(),
        LookAtPage {
            extension: extension.clone(),
            page: Some(board),
            of: PageOf::Project { project },
            at: None,
            page_hash: None,
            supports_prompt: false,
            supports_destination: false,
            supports_copy: false,
            reload: false,
        },
    ))
    .await
    .unwrap();
    assert_eq!(says(board_view), "board:shop");

    acme.signs_in().await;
    let default_view = meh_testing::soon(look_at_page(
        acme.gateway.clone(),
        acme.caller(),
        LookAtPage {
            extension: extension.clone(),
            page: None,
            of: PageOf::Account,
            at: None,
            page_hash: None,
            supports_prompt: false,
            supports_destination: false,
            supports_copy: false,
            reload: false,
        },
    ))
    .await
    .unwrap();
    let traces_view = meh_testing::soon(look_at_page(
        acme.gateway.clone(),
        acme.caller(),
        LookAtPage {
            extension,
            page: Some(traces),
            of: PageOf::Account,
            at: None,
            page_hash: None,
            supports_prompt: false,
            supports_destination: false,
            supports_copy: false,
            reload: false,
        },
    ))
    .await
    .unwrap();
    assert_eq!(says(default_view.clone()), "default:true");
    assert_eq!(says(traces_view.clone()), "traces:true");
    assert_ne!(default_view.from, traces_view.from);
}

#[tokio::test]
async fn older_clients_without_prompt_support_can_deserialize_api_19_views() {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "snake_case")]
    #[expect(dead_code, reason = "deserialization shape check")]
    enum OldDoes {
        Action(Value),
        Link(String),
    }

    #[derive(serde::Deserialize)]
    struct OldButton {
        #[expect(dead_code, reason = "deserialization shape check")]
        label: String,
        #[serde(flatten)]
        does: OldDoes,
    }

    #[derive(serde::Deserialize)]
    #[serde(default)]
    #[derive(Default)]
    struct OldRow {
        title: String,
        buttons: Vec<OldButton>,
    }

    #[derive(serde::Deserialize)]
    #[serde(tag = "view", rename_all = "snake_case")]
    enum OldView {
        Column {
            children: Vec<OldView>,
        },
        Rows {
            rows: Vec<OldRow>,
        },
        Buttons {
            buttons: Vec<OldButton>,
        },
        #[serde(other)]
        Unknown,
    }

    let manifest = json!({
        "name": "kit",
        "description": "UI kit",
        "extensions": {"tools.meh": {
            "api": 19,
            "panel": {"name": "Kit", "icon": "box"},
            "page": {"name": "Kit", "icon": "box", "of": "project"},
        }},
    });
    let code = r#"
        import { extension, ui } from "meh";
        const draw = () => ui.column(
            ui.stats([{ label: "Errors", value: "12", tone: "bad" }]),
            ui.chart({ labels: ["00:00", "01:00"], series: [{ label: "p95", values: [10, 20] }], unit: "ms" }),
            ui.rows([{
                title: "CALC-4",
                tone: "bad",
                buttons: [
                    ui.prompt("Investigate", "Check CALC-4", { primary: true }),
                    ui.link("Docs", "https://acme.example"),
                ],
            }]),
            ui.buttons(
                ui.prompt("Fix it", "Fix CALC-4"),
                ui.link("More", "https://acme.example/more"),
            ),
        );
        export default extension({
            panel: { render: draw },
            page: { render: draw },
        });
    "#;
    let desk = Desk::with(Package::new(manifest.to_string(), code));
    let extension = TOY.to_owned();
    let project = desk.gateway.with(|core| {
        core.view().index().threads[&desk.thread]
            .target
            .project()
            .unwrap()
    });

    let old_panel = meh_testing::soon(look_at_panel(
        desk.gateway.clone(),
        desk.on_the_phone(),
        LookAtPanel {
            thread: desk.thread,
            panel: extension.clone(),
            at: None,
            page_hash: None,
            supports_prompt: false,
            supports_copy: false,
        },
    ))
    .await
    .unwrap();
    let Saw::View(old_panel_view) = old_panel.is else {
        panic!("expected view, got {:?}", old_panel.is);
    };
    let old_parsed: OldView =
        serde_json::from_value(serde_json::to_value(&old_panel_view).unwrap()).unwrap();
    let OldView::Column { children } = old_parsed else {
        panic!("expected column");
    };
    assert!(matches!(children[0], OldView::Unknown));
    assert!(matches!(children[1], OldView::Unknown));
    let OldView::Rows { rows } = &children[2] else {
        panic!("expected rows");
    };
    assert_eq!(rows[0].title, "CALC-4");
    assert_eq!(rows[0].buttons.len(), 1);
    assert!(matches!(rows[0].buttons[0].does, OldDoes::Link(_)));
    let OldView::Buttons { buttons } = &children[3] else {
        panic!("expected buttons");
    };
    assert_eq!(buttons.len(), 1);
    assert!(matches!(buttons[0].does, OldDoes::Link(_)));

    let old_page = meh_testing::soon(look_at_page(
        desk.gateway.clone(),
        desk.on_the_phone(),
        LookAtPage {
            extension: extension.clone(),
            page: None,
            of: PageOf::Project { project },
            at: None,
            page_hash: None,
            supports_prompt: false,
            supports_destination: false,
            supports_copy: false,
            reload: false,
        },
    ))
    .await
    .unwrap();
    let Saw::View(old_page_view) = old_page.is else {
        panic!("expected page view");
    };
    assert!(
        serde_json::from_value::<OldView>(serde_json::to_value(&old_page_view).unwrap()).is_ok()
    );

    let new_page = meh_testing::soon(look_at_page(
        desk.gateway.clone(),
        desk.on_the_phone(),
        LookAtPage {
            extension,
            page: None,
            of: PageOf::Project { project },
            at: None,
            page_hash: None,
            supports_prompt: true,
            supports_destination: false,
            supports_copy: false,
            reload: false,
        },
    ))
    .await
    .unwrap();
    let Saw::View(new_page_view) = new_page.is else {
        panic!("expected new page view");
    };
    assert!(new_page_view.has_prompts());
}

#[tokio::test(flavor = "multi_thread")]
async fn page_reload_passes_option_excludes_as_of_rate_limits_and_strips_destination_for_old_clients()
 {
    let (acme, _bench) = Acme::opens().await;
    let project_id = ProjectId::made_at(77);
    acme.gateway.set(project(project_id, "shop")).unwrap();
    let manifest = json!({
        "name": "acme",
        "description": "Acme",
        "extensions": {"tools.meh": {
            "api": 20,
            "name": "Acme",
            "icon": "box",
            "account": {
                "authorize": "https://acme.dev/authorize",
                "token": "https://acme.dev/token",
                "client": "c",
                "hosts": {"acme.dev": "Bearer"},
            },
            "page": {"name": "Issues", "of": "account"},
            "pages": {
                "traces": {"name": "Traces", "of": "account"},
                "board": {"name": "Board", "of": "project"},
            },
        }}
    })
    .to_string();
    let code = r#"import { extension, ui, type AccountPage, type Project } from "meh";
export default extension<AccountPage | Project>({
  page: {
    render(_its: AccountPage, _at, options) {
      return ui.updated(
        1700000000000,
        ui.column(
          ui.text(`issues:${Boolean(options?.reload)}`),
          ui.rows([{
            title: "Open trace",
            destination: { page: "traces", at: { id: "t1" } },
            buttons: [
              ui.destination("Go", { page: "traces", at: { id: "t1" } }),
              ui.link("Docs", "https://acme.dev"),
            ],
          }]),
          ui.buttons(
            ui.destination("All traces", { page: "traces" }),
            ui.link("More", "https://acme.dev/more"),
          ),
        ),
      );
    },
  },
  pages: {
    traces: {
      render(_its: AccountPage, _at, options) {
        return ui.text(`traces:${Boolean(options?.reload)}`);
      },
    },
    board: {
      render(project: Project, _at, options) {
        return ui.text(`board:${project.name}:${Boolean(options?.reload)}`);
      },
    },
  },
});"#;
    acme.keeps(Package::new(manifest, code));
    acme.signs_in().await;

    let extension = acme.id.as_str().to_owned();
    let traces: meh_proto::extension::PageId = "traces".parse().unwrap();
    let board: meh_proto::extension::PageId = "board".parse().unwrap();

    let normal = meh_testing::soon(look_at_page(
        acme.gateway.clone(),
        acme.caller(),
        LookAtPage {
            extension: extension.clone(),
            page: None,
            of: PageOf::Account,
            at: None,
            page_hash: None,
            supports_prompt: true,
            supports_destination: true,
            supports_copy: false,
            reload: false,
        },
    ))
    .await
    .unwrap();
    assert_eq!(normal.around.updated_ms, Some(1_700_000_000_000));
    let Saw::View(normal_view) = &normal.is else {
        panic!("expected view");
    };
    assert_eq!(normal_view.destinations().len(), 3);
    assert!(normal_view.to_plain_text().contains("issues:false"));

    let forced = meh_testing::soon(look_at_page(
        acme.gateway.clone(),
        acme.caller(),
        LookAtPage {
            extension: extension.clone(),
            page: None,
            of: PageOf::Account,
            at: None,
            page_hash: None,
            supports_prompt: true,
            supports_destination: true,
            supports_copy: false,
            reload: true,
        },
    ))
    .await
    .unwrap();
    assert_eq!(
        forced.as_of, normal.as_of,
        "reload must not pollute as_of or query identity"
    );
    let Saw::View(forced_view) = &forced.is else {
        panic!("expected view");
    };
    assert!(forced_view.to_plain_text().contains("issues:true"));

    let throttled = meh_testing::soon(look_at_page(
        acme.gateway.clone(),
        acme.caller(),
        LookAtPage {
            extension: extension.clone(),
            page: None,
            of: PageOf::Account,
            at: None,
            page_hash: None,
            supports_prompt: true,
            supports_destination: true,
            supports_copy: false,
            reload: true,
        },
    ))
    .await
    .unwrap();
    let Saw::View(throttled_view) = &throttled.is else {
        panic!("expected view");
    };
    assert!(
        throttled_view.to_plain_text().contains("issues:false"),
        "rapid reload within 2s must be downgraded to reload: false"
    );

    let named_forced = meh_testing::soon(look_at_page(
        acme.gateway.clone(),
        acme.caller(),
        LookAtPage {
            extension: extension.clone(),
            page: Some(traces),
            of: PageOf::Account,
            at: None,
            page_hash: None,
            supports_prompt: true,
            supports_destination: true,
            supports_copy: false,
            reload: true,
        },
    ))
    .await
    .unwrap();
    assert_eq!(says(named_forced), "traces:true");

    let project_forced = meh_testing::soon(look_at_page(
        acme.gateway.clone(),
        acme.caller(),
        LookAtPage {
            extension: extension.clone(),
            page: Some(board),
            of: PageOf::Project {
                project: project_id,
            },
            at: None,
            page_hash: None,
            supports_prompt: true,
            supports_destination: true,
            supports_copy: false,
            reload: true,
        },
    ))
    .await
    .unwrap();
    assert_eq!(says(project_forced), "board:shop:true");

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "snake_case")]
    #[expect(dead_code, reason = "deserialization shape check")]
    enum OldDoes {
        Action(Value),
        Link(String),
        Prompt(Value),
    }
    #[derive(serde::Deserialize)]
    struct OldButton {
        #[serde(flatten)]
        does: OldDoes,
    }
    #[derive(Default, serde::Deserialize)]
    #[serde(default)]
    struct OldRow {
        buttons: Vec<OldButton>,
    }
    #[derive(serde::Deserialize)]
    #[serde(tag = "view", rename_all = "snake_case")]
    enum OldView {
        Column {
            children: Vec<OldView>,
        },
        Rows {
            rows: Vec<OldRow>,
        },
        Buttons {
            buttons: Vec<OldButton>,
        },
        #[serde(other)]
        Other,
    }

    let old_client = meh_testing::soon(look_at_page(
        acme.gateway.clone(),
        acme.caller(),
        LookAtPage {
            extension,
            page: None,
            of: PageOf::Account,
            at: None,
            page_hash: None,
            supports_prompt: true,
            supports_destination: false,
            supports_copy: false,
            reload: false,
        },
    ))
    .await
    .unwrap();
    let Saw::View(old_view) = old_client.is else {
        panic!("expected view");
    };
    let parsed: OldView = serde_json::from_value(serde_json::to_value(&old_view).unwrap()).unwrap();
    let OldView::Column { children } = parsed else {
        panic!("expected column");
    };
    let OldView::Rows { rows } = &children[1] else {
        panic!("expected rows");
    };
    assert_eq!(rows[0].buttons.len(), 1);
    assert!(matches!(rows[0].buttons[0].does, OldDoes::Link(_)));
    let OldView::Buttons { buttons } = &children[2] else {
        panic!("expected buttons");
    };
    assert_eq!(buttons.len(), 1);
    assert!(matches!(buttons[0].does, OldDoes::Link(_)));
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_reload_render_rolls_back_rate_limit_so_immediate_retry_reloads() {
    let (acme, _bench) = Acme::opens().await;
    let manifest = json!({
        "name": "acme",
        "description": "Acme",
        "extensions": {"tools.meh": {
            "api": 20,
            "name": "Acme",
            "icon": "box",
            "account": {
                "authorize": "https://acme.dev/authorize",
                "token": "https://acme.dev/token",
                "client": "c",
                "hosts": {"acme.dev": "Bearer"},
            },
            "page": {"name": "Issues", "of": "account"},
        }}
    })
    .to_string();
    let code = r#"import { extension, ui, type AccountPage } from "meh";
export default extension<AccountPage>({
  page: {
    async render(its: AccountPage, _at, options) {
      if (options?.reload) {
        const res = await its.get<{ ok: boolean }>("https://acme.dev/refresh");
        return ui.text(`reloaded:${res.ok}`);
      }
      return ui.text("cached");
    },
  },
});"#;
    acme.keeps(Package::new(manifest, code));
    acme.signs_in().await;
    let extension = acme.id.as_str().to_owned();

    let missing: meh_proto::extension::PageId = "nope".parse().unwrap();
    assert!(
        meh_testing::soon(look_at_page(
            acme.gateway.clone(),
            acme.caller(),
            LookAtPage {
                extension: extension.clone(),
                page: Some(missing),
                of: PageOf::Account,
                at: None,
                page_hash: None,
                supports_prompt: false,
                supports_destination: false,
                supports_copy: false,
                reload: true,
            },
        ))
        .await
        .is_err()
    );

    acme.says("https://acme.dev/refresh", 500, None, json!({"err": 1}));
    let failed = meh_testing::soon(look_at_page(
        acme.gateway.clone(),
        acme.caller(),
        LookAtPage {
            extension: extension.clone(),
            page: None,
            of: PageOf::Account,
            at: None,
            page_hash: None,
            supports_prompt: false,
            supports_destination: false,
            supports_copy: false,
            reload: true,
        },
    ))
    .await
    .unwrap();
    assert!(matches!(failed.is, Saw::Failed(_)), "{failed:?}");

    acme.says("https://acme.dev/refresh", 200, None, json!({"ok": true}));
    let retried = meh_testing::soon(look_at_page(
        acme.gateway.clone(),
        acme.caller(),
        LookAtPage {
            extension,
            page: None,
            of: PageOf::Account,
            at: None,
            page_hash: None,
            supports_prompt: false,
            supports_destination: false,
            supports_copy: false,
            reload: true,
        },
    ))
    .await
    .unwrap();
    assert_eq!(
        says(retried),
        "reloaded:true",
        "immediate retry after failed reload must still run with reload: true"
    );
}
