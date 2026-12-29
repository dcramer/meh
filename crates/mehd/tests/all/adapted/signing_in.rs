use crate::runner_updates::real_node;
use meh_daemon_common::home::Home;
use meh_link::{
    api::{
        FoundAccount, Report, TerminalAction,
        gateway_rpc::{self, GatewayEnvelope},
        profiles::Began,
        worker_commands::{BeginAgentSignIn, Terminal, WhoSignedIn, terminal_of_sign_in},
    },
    habitat::HabitatKind,
    pairing::Bytes,
    shared::{Profile, State},
};
use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice, TurnEnd},
    extension::{InstalledExtension, Package},
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    profile::{Account, Harness, Organization},
    thread::Summary,
};
use mehd::{
    adapter::agents::{Agents, Programs},
    agent_socket::AgentSocket,
    install::Installer,
    local_device::{LocalDevice, Session},
    runner::client::Runners,
    store::Store,
    tools::Tools,
    worker::{NewThread, Update, Worker},
};
use serde::de::DeserializeOwned;
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs::Permissions,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};
use tokio::sync::{Mutex, mpsc};

const ACME: &str = "acme";
const ITS_PROGRAM: &str = r#"#!/bin/sh
case "$1" in
  login)
    printf 'Open https://acme.dev/login\nPaste the code: '
    read -r who
    [ -n "$who" ] || exit 1
    printf '{"email":"%s@acme.dev","plan":"Pro"}' "$who" > "$ACME_HOME/auth.json" ;;
  logout) rm "$ACME_HOME/auth.json" ;;
esac
"#;

fn acme() -> Harness {
    Harness::added(ACME).unwrap()
}

fn its_extension() -> Package {
    extension_with(false)
}

fn extension_with(one_a_device: bool) -> Package {
    let mut agent = json!({
        "adapter": {"protocol": 2, "command": "node", "args": ["${PLUGIN_ROOT}/adapter.mjs"]},
        "program": {"npm": "@acme/agent", "since": "1.2.0"},
        "sign_in": {
            "at": {"name": "Acme", "hosts": ["acme.dev"],
                "code": {"paste_when_asked": "Paste the code"}},
            "login_args": ["login"], "logout_args": ["logout"], "home_env": "ACME_HOME",
            "watched_files": ["auth.json"], "single_account": one_a_device,
        },
    });
    if !one_a_device {
        agent["sign_in"]["sandbox_file"] = json!("auth.json");
    }
    let its = json!({"api": 13, "name": "Acme", "agent": agent});
    let manifest = json!({"name": ACME, "extensions": {"tools.meh": its}});
    let mut package = Package::new(manifest.to_string(), "");
    let adapter = include_str!("agent.mjs").into();
    package.files.insert("adapter.mjs".to_owned(), adapter);
    package
}

struct Device {
    folder: meh_testing::TestDir,
    installer: Arc<Installer>,
    agents: Arc<Agents>,
    local_device: LocalDevice,
    runners: Arc<Runners>,
    session: Session,
    reports: Mutex<mpsc::Receiver<Report>>,
    profile: ProfileId,
}

impl Drop for Device {
    fn drop(&mut self) {
        self.runners.kill_spawned_now();
    }
}

impl Device {
    async fn new() -> Self {
        let folder = meh_testing::TestDir::new();
        folder.repository("repo");
        folder.write("agents/with-acme-1.2.0/program", "acme/acme");
        let program = folder.write("agents/with-acme-1.2.0/acme/acme", ITS_PROGRAM);
        std::fs::set_permissions(program, Permissions::from_mode(0o700)).unwrap();
        for made in ["trees", "user", "meh"] {
            std::fs::create_dir_all(folder.join(made)).unwrap();
        }
        let home = Home(folder.join("meh"));
        let mehd = PathBuf::from(env!("CARGO_BIN_EXE_mehd"));
        let tools = Tools::new();
        let host = Arc::new(tools.clone());
        let runners = Runners::new(home.clone(), mehd.clone(), host.clone());
        let installer = Arc::new(Installer::new(folder.join("agents"), real_node()));
        let programs = Programs {
            openai: String::new(),
            installer: installer.clone(),
        };
        let agent_socket = AgentSocket::new(&folder.join("run"), mehd);
        let runtime = runners.runtime();
        let agents = Arc::new(Agents::new(programs, host, agent_socket, runtime.clone()));
        let store = Store::open(&folder.join("threads.db")).unwrap();
        let worker = Worker::start(store, agents.clone(), runtime.clone()).unwrap();
        let (own, user) = (DeviceId::made_at(1), folder.join("user"));
        let local_device =
            LocalDevice::new(own, home, user, worker, agents.clone(), runtime).unwrap();
        tools.connect(local_device.clone());
        runners.attach_all(false).await.unwrap();
        runners.begin_all(BTreeMap::new(), BTreeMap::new()).await;
        let (session, reports) = local_device.open(None).await;
        Self {
            folder,
            installer,
            agents,
            local_device,
            runners,
            session,
            reports: Mutex::new(reports),
            profile: ProfileId::made_at(1),
        }
    }

    async fn restarts(&mut self) {
        let (home, worker) = (
            self.local_device.home().clone(),
            self.local_device.worker().clone(),
        );
        let (own, user) = (self.local_device.own(), self.folder.join("user"));
        let (agents, runtime) = (self.agents.clone(), self.runners.runtime());
        self.local_device = LocalDevice::new(own, home, user, worker, agents, runtime).unwrap();
        let (session, reports) = self.local_device.open(None).await;
        (self.session, self.reports) = (session, Mutex::new(reports));
    }

    async fn asks<T: DeserializeOwned>(
        &self,
        id: u64,
        what: gateway_rpc::GatewayRequest,
    ) -> Result<T, String> {
        let order = GatewayEnvelope {
            id,
            device: None,
            traceparent: None,
            what,
        };
        let mut reports = self.reports.lock().await;
        self.session.handle_request(order).await;
        loop {
            let report = meh_testing::soon(reports.recv()).await.unwrap();
            if let Report::Answer { order, result } = report
                && order == id
            {
                let answer = result.map_err(|failure| failure.to_string())?;
                return Ok(serde_json::from_value(answer).unwrap());
            }
        }
    }

    async fn knows(&self, profile: Option<Account>) {
        self.knows_of(&its_extension(), acme(), profile).await;
    }

    async fn knows_of(&self, package: &Package, harness: Harness, profile: Option<Account>) {
        let kept = InstalledExtension::without_files(package).with_files_of(package);
        let mut state = State::default();
        state.extensions.insert(ACME.to_owned(), kept);
        if let Some(account) = profile {
            let profile = Profile {
                name: "Dana".into(),
                harness,
                account,
                group: None,
            };
            state.profiles.insert(self.profile, profile);
        }
        let state = Box::new(state);
        self.asks::<()>(1, gateway_rpc::State { state }.into())
            .await
            .unwrap();
    }

    async fn begins(&self, id: u64) -> Result<Began, String> {
        self.begins_for(id, self.profile).await
    }

    async fn begins_for(&self, id: u64, profile: ProfileId) -> Result<Began, String> {
        self.begins_in(id, profile, None).await
    }

    async fn begins_in(
        &self,
        id: u64,
        profile: ProfileId,
        habitat: Option<HabitatKind>,
    ) -> Result<Began, String> {
        let begin = BeginAgentSignIn {
            id,
            harness: acme(),
            profile,
            habitat,
            mark: None,
        };
        let command = begin.into();
        self.asks(id, gateway_rpc::Worker { command }.into()).await
    }

    async fn signs_in(&self, id: u64, says: &str) -> Result<Option<FoundAccount>, String> {
        assert_eq!(self.begins(id).await, Ok(Began::Opened));
        self.types(id, says).await
    }

    async fn types(&self, id: u64, says: &str) -> Result<Option<FoundAccount>, String> {
        self.enters(id, says).await;
        self.who(id).await
    }

    async fn enters(&self, id: u64, says: &str) {
        let line = Bytes(format!("{says}\n").into_bytes());
        let action = TerminalAction::Type { bytes: line };
        let terminal = terminal_of_sign_in(id);
        let command = Terminal { terminal, action }.into();
        let types =
            self.asks::<Option<serde_json::Value>>(id, gateway_rpc::Worker { command }.into());
        types.await.unwrap();
    }

    async fn who(&self, id: u64) -> Result<Option<FoundAccount>, String> {
        let who = async || {
            let command = WhoSignedIn { id }.into();
            self.asks(id, gateway_rpc::Worker { command }.into()).await
        };
        let has_ended = |who: &Result<_, String>| {
            let is_open = "that sign-in hasn't ended";
            who.as_ref().map_or_else(|it| it != is_open, |_| true)
        };
        meh_testing::until(who, has_ended).await
    }

    async fn starts(&self, number: u64) -> ThreadId {
        let new = NewThread {
            sandbox: None,
            message: None,
            is_chat: false,
            is_folder: false,
            id: ThreadId::made_at(number),
            title: Some("Look".into()),
            setup: Default::default(),
            project: ProjectId::made_at(1),
            profile: self.profile,
            choice: ModelChoice {
                model: "acme-1".into(),
                effort: None,
            },
            repo: self.folder.join("repo"),
            root: self.folder.join("trees"),
            from: "main".into(),
            parent: None,
            sender: None,
            content: vec![Block::text("Look around")],
            device: None,
            notes: Default::default(),
            not_fetched: None,
        };
        self.local_device.worker().create(new).await.unwrap()
    }

    async fn finishes(&self, number: u64) -> ThreadId {
        let mut updates = self.local_device.worker().updates();
        let thread = self.starts(number).await;
        loop {
            let update = meh_testing::soon(updates.recv()).await.unwrap();
            if let Update::Event { event, .. } = update
                && let EventKind::TurnFinished { end, .. } = event.kind
            {
                assert_eq!(end, TurnEnd::Finished);
                return thread;
            }
        }
    }

    fn was_said(&self, thread: ThreadId, words: &str) -> bool {
        let events = self.local_device.worker().after(thread, 0, 100).unwrap();
        let says = |kind: &EventKind| serde_json::to_string(kind).unwrap();
        events.iter().any(|event| says(&event.kind).contains(words))
    }

    async fn until(&self, thread: ThreadId, is: impl Fn(&Summary) -> bool) -> Summary {
        let summary = async || {
            let mut all = self.local_device.worker().all().unwrap();
            all.remove(&thread).map(|(_, summary)| summary)
        };
        let is = |its: &Option<Summary>| its.as_ref().is_some_and(&is);
        meh_testing::until(summary, is).await.unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_added_agent_signs_in_and_only_that_account_pays() {
    let device = Device::new().await;
    device.knows(None).await;
    assert_eq!(device.signs_in(2, "").await, Ok(None), "it was given up");
    let found = device.signs_in(3, "dana").await.unwrap().unwrap();
    let Account::Subscription { email, plan, .. } = &found.account else {
        panic!("{found:?}");
    };
    let said = (email.as_deref(), plan.as_deref());
    assert_eq!(said, (Some("dana@acme.dev"), Some("Pro")));
    assert_eq!(found.models[0].id, "acme-1");

    device.knows(Some(found.account)).await;
    let profile = device.profile;
    let limits = device.local_device.catalog().limits(profile).await.unwrap();
    assert_eq!(limits.unwrap()[0].left_percent(0), Some(70.5));

    let thread = device.finishes(1).await;
    assert!(device.was_said(thread, "dana@acme.dev paid for 1"));

    let accounts = device.folder.join("meh/accounts");
    let folders = std::fs::read_dir(accounts).unwrap();
    let mut kept = folders.map(|its| its.unwrap().path().join("auth.json"));
    let kept = kept.find(|its| its.is_file()).unwrap();
    std::fs::write(kept, r#"{"email":"sam@client.co"}"#).unwrap();
    let limits = device.local_device.catalog().limits(profile).await;
    assert!(limits.is_err(), "these are Sam's: {limits:?}");
    let content = vec![Block::text("And there?")];
    let person = Some(DeviceId::made_at(1));
    let worker = device.local_device.worker();
    worker.send(thread, content, person).await.unwrap();
    for refused in [thread, device.starts(2).await] {
        let waits = device.until(refused, |its| its.sign_in.is_some()).await;
        assert!(waits.sign_in.unwrap().contains("Acme"));
    }
    assert!(!device.was_said(thread, "sam@client.co"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_added_agent_runs_with_what_its_device_is_set_up_with() {
    let device = Device::new().await;
    let sessions = device.folder.join("sessions");
    let set_up_with = |way: &str| {
        let mut package = its_extension();
        let mut manifest: serde_json::Value = serde_json::from_str(&package.manifest).unwrap();
        let agent = &mut manifest["extensions"]["tools.meh"]["agent"];
        agent["adapter"]["args"] = json!(["${PLUGIN_ROOT}/adapter.mjs", way, sessions]);
        agent["local"] = json!({"home": ".acme", "accounts": {
            "ACME_TOKEN": {"name": "Acme Cloud", "on_a_plan": false}}});
        package.manifest = manifest.to_string().into();
        package
    };
    device.knows_of(&set_up_with("OTHER"), acme(), None).await;
    device.installer.expect(&[acme()].into());
    let found = device.local_device.look_for_accounts().await;
    assert_eq!(found, [], "its extension doesn't know that one");

    let cloud = set_up_with("ACME_TOKEN");
    device.knows_of(&cloud, acme(), None).await;
    let found = device.local_device.look_for_accounts().await;
    let [found] = &found[..] else {
        panic!("{found:?}");
    };
    assert_eq!(found.account, Account::on_device("ACME_TOKEN"));
    let its = Some(found.account.clone());
    device.knows_of(&cloud, acme(), its).await;
    let thread = device.finishes(1).await;
    assert!(device.was_said(thread, "ACME_TOKEN paid for 1"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_stays_with_the_extension_and_the_agent_it_began_for() {
    let device = Device::new().await;
    device.knows(None).await;
    assert_eq!(device.begins(2).await, Ok(Began::Opened));
    let mut newer = its_extension();
    let adapter = newer.files.get_mut("adapter.mjs").unwrap();
    *adapter = format!("{adapter}\n").into();
    device.knows_of(&newer, acme(), None).await;
    let refused = device.types(2, "dana").await.unwrap_err();
    assert_eq!(refused, "Acme was updated meanwhile. Sign in again");

    let key = Account::key("sk-1234");
    device.knows_of(&newer, Harness::IN_MEH[0], Some(key)).await;
    let refused = device.begins(3).await.unwrap_err();
    assert!(refused.contains("Dana is a profile for"), "{refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_one_signs_in_at_a_time_if_a_device_has_one_account() {
    let device = Device::new().await;
    let another = ProfileId::made_at(2);
    device.knows(None).await;
    assert_eq!(device.begins(2).await, Ok(Began::Opened));
    assert_eq!(device.begins_for(3, another).await, Ok(Began::Opened));

    let device = Device::new().await;
    let one = extension_with(true);
    device.knows_of(&one, acme(), None).await;
    assert_eq!(device.begins(2).await, Ok(Began::Opened));
    let refused = device.begins_for(3, another).await.unwrap_err();
    assert!(refused.contains("already"), "{refused}");
    assert!(device.types(2, "dana").await.unwrap().is_some());
    assert_eq!(device.begins_for(4, another).await, Ok(Began::Opened));

    device.enters(4, "sam").await;
    let tries = AtomicU64::new(5);
    let begins = async || device.begins(tries.fetch_add(1, Relaxed)).await;
    let began = meh_testing::until(begins, Result::is_ok).await;
    assert_eq!(began, Ok(Began::Opened), "nobody has to ask who it was");
    assert!(device.who(4).await.is_err(), "that one is let go of");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_for_sandboxes_is_kept_only_if_its_the_profiles() {
    let device = Device::new().await;
    let dana = Account::Subscription {
        email: Some("dana@acme.dev".to_owned()),
        plan: Some("Pro".to_owned()),
        organization: None,
    };
    device.knows(Some(dana.clone())).await;
    let all = Home(device.folder.join("meh")).sign_ins_of_sandboxes();
    let kept = all.join(device.profile.to_string());
    let signs_in = async |id: u64, says: &str| {
        let sandbox = Some(HabitatKind::Sandbox);
        let began = device.begins_in(id, device.profile, sandbox).await;
        assert_eq!(began, Ok(Began::Opened));
        device.types(id, says).await
    };
    let is_ready = || {
        let habitats = device.local_device.info().habitats;
        habitats.signed_in_for_sandboxes.contains(&device.profile)
    };
    let refused = signs_in(2, "sam").await.unwrap_err();
    assert_eq!(refused, "that isn't the account it had");
    assert!(!kept.exists() && !is_ready());

    std::fs::create_dir_all(&kept).unwrap();
    std::fs::write(kept.join("before-an-update.json"), "old").unwrap();
    let found = signs_in(3, "dana").await.unwrap().unwrap();
    assert_eq!(found.account, dana);
    let left = std::fs::read_dir(&kept).unwrap();
    let left: Vec<_> = left.map(|its| its.unwrap().file_name()).collect();
    assert_eq!(left, ["auth.json"]);
    assert!(is_ready());
    let all = std::fs::read_dir(&all).unwrap().count();
    assert_eq!(all, 1, "where they signed in is gone");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_for_sandboxes_survives_a_restart_but_not_another_company() {
    let mut device = Device::new().await;
    let danas = |company: Option<&str>| Account::Subscription {
        email: Some("dana@acme.dev".to_owned()),
        plan: Some("Pro".to_owned()),
        organization: company.map(|id| Organization {
            id: id.to_owned(),
            name: "Acme".to_owned(),
        }),
    };
    device.knows(Some(danas(None))).await;
    let all = Home(device.folder.join("meh")).sign_ins_of_sandboxes();
    let kept = all.join(device.profile.to_string()).join("auth.json");
    for (id, was_checking) in [(2, false), (3, true)] {
        let sandbox = Some(HabitatKind::Sandbox);
        let began = device.begins_in(id, device.profile, sandbox).await;
        assert_eq!(began, Ok(Began::Opened));
        device.enters(id, "dana").await;
        let runtime = device.runners.runtime();
        let terminal = terminal_of_sign_in(id);
        let succeeded = async || runtime.has_terminal_succeeded(&terminal);
        meh_testing::until(succeeded, |it| *it).await;
        if was_checking {
            let worker = device.local_device.worker();
            let mut saved: serde_json::Value = worker.setting("signing_in").unwrap();
            let last = saved.as_array_mut().unwrap().last_mut().unwrap();
            last["is"] = json!("checking");
            worker.set_setting("signing_in", &saved).unwrap();
        }
        device.restarts().await;
        device.local_device.look_for_accounts().await;
        assert!(!kept.exists());
        device.knows(Some(danas(None))).await;
        let found = device.who(id).await.unwrap().unwrap();
        assert_eq!(found.account, danas(None));
        assert!(kept.exists());

        let folder = || std::fs::metadata(kept.parent().unwrap()).unwrap().ino();
        let shown_to_sandboxes = folder();
        device.knows(Some(danas(Some("o1")))).await;
        assert!(!kept.exists(), "it may be another plan's");
        assert_eq!(folder(), shown_to_sandboxes, "an open one sees the next");
        device.knows(Some(danas(None))).await;
    }
}
