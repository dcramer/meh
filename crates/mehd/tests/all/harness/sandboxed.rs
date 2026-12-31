use super::{
    bench::{A_CHATGPT_PLAN, Bench, ends},
    mind::Does,
    network::listen,
    shared_key::on_a_shared_key,
    site::WHAT_LOOK_SAYS,
};
use crate::sandbox::{leads_to, needs_a_sandbox};
use meh_daemon_common::home::Home;
use meh_link::tls::GatewayCertificate;
use meh_proto::{
    event::TurnEnd,
    extension::Provider,
    id::{KeyId, ProfileId, ThreadId},
    profile::{Account, Harness},
};
use mehd::{
    adapter::{
        Reply,
        agents::{Agents, Programs},
    },
    git::git,
    habitat::{
        HabitatLocation, NewSandbox, Worktree,
        sandbox::{
            LocalSandboxProvider, SandboxContext, SandboxLookup, SandboxRuntimeConfig,
            egress_proxy::{BlockedRequest, EgressProxyConfig, ProxyHost},
            isolation::platform_backend,
            layout::SandboxLayout,
        },
    },
    harness::Described,
    runner::{client::Runners, multi_runtime::MultiRuntime},
    store::Store,
    worker::{Limits, Worker},
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::{io::copy_bidirectional, net::TcpStream};
use tokio_rustls::TlsAcceptor;

const REAL: &str = "the-real-key";
const RENEWED: &str = "the-renewed-key";
const LOOKS_FOR_A_KEY: &str = "env; cat /proc/*/environ | tr '\\0' '\\n'; \
     grep -rsE 'the-(real|renewed)''-key' \"$HOME/..\" \"$HOME/../../..\"";

struct Owner {
    harness: Harness,
    account: Account,
    key: Arc<Mutex<String>>,
}

impl ProxyHost for Owner {
    fn branch(&self, _: ThreadId) -> Option<String> {
        None
    }

    fn model_key(&self, _: ProfileId) -> Reply<'_, String> {
        Box::pin(async { Ok(self.key.lock().unwrap().clone()) })
    }

    fn on_blocked(&self, _: ThreadId, _: BlockedRequest) {}

    fn on_git_push(&self, _: ThreadId) {}
}

impl SandboxContext for Owner {
    fn proxy_config(&self, thread: ThreadId) -> Result<EgressProxyConfig, String> {
        Ok(EgressProxyConfig {
            dev_server_port: None,
            thread,
            profile: ProfileId::made_at(1),
            repository: "acme/api".to_owned(),
            models: Described::default()
                .gets_to_its_models(self.harness, &self.account, Some(&acme()))
                .unwrap(),
        })
    }
}

fn acme() -> Provider {
    let at = |path: &str| json!({"url": format!("https://models.acme.dev{path}")});
    let its = json!({
        "apis": {"messages": at(""), "responses": at("/v1")},
        "models": at("/v1/models"),
        "check": at("/v1/key"),
    });
    serde_json::from_value(its).unwrap()
}

struct Saved(PathBuf);

impl SandboxLookup for Saved {
    fn thread_habitat(
        &self,
        thread: ThreadId,
    ) -> Result<Option<(Worktree, HabitatLocation)>, String> {
        let local = Store::open(&self.0).unwrap().local(thread).ok();
        Ok(local.map(|local| (local.worktree, local.lives_in)))
    }
}

async fn over_tls(api: &str) -> std::net::SocketAddr {
    let api = api.trim_start_matches("http://").trim_end_matches("/v1");
    let api = api.to_owned();
    let certificate = GatewayCertificate::generate().unwrap();
    let tls = TlsAcceptor::from(Arc::new(certificate.server_config().unwrap()));
    let (listener, at) = listen().await;
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            let (tls, api) = (tls.clone(), api.clone());
            tokio::spawn(async move {
                let mut client = tls.accept(client).await?;
                let mut api = TcpStream::connect(api).await?;
                copy_bidirectional(&mut client, &mut api).await
            });
        }
    });
    at
}

fn node() -> PathBuf {
    let mut asks = std::process::Command::new("node");
    let done = asks.args(["-p", "process.execPath"]).output().unwrap();
    String::from_utf8(done.stdout).unwrap().trim().into()
}

struct Sandboxed {
    bench: Bench,
    home: Home,
    account: Account,
    key: Arc<Mutex<String>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Pays {
    WithAKey,
    OnAPlan,
    AtAProvider,
}

struct Running {
    multi_runtime: Arc<MultiRuntime>,
    worker: Worker,
}

impl Sandboxed {
    async fn new(harness: Harness, pays: Pays) -> Self {
        let mut bench = Bench::pretend(harness, false).await;
        bench.node = node();
        bench.sign_in.api_key = (pays == Pays::WithAKey).then(|| REAL.to_owned());
        bench.on_a_chatgpt_plan = pays == Pays::OnAPlan;
        if pays == Pays::AtAProvider {
            bench.pays_with_a_shared_key(REAL, &[on_a_shared_key(harness)]);
        }
        bench.openai.account.lock().unwrap().key = REAL.to_owned();
        let repo = bench.site.path("repo");
        bench.site.has_the_skill_look(".agents/skills");
        let on_github = "https://github.com/acme/api.git";
        git(&repo, ["remote", "add", "origin", on_github]).unwrap();
        git(&repo, ["config", "http.proxy", "http://127.0.0.1:1"]).unwrap();
        git(&repo, ["config", "user.name", "Ada"]).unwrap();
        git(&repo, ["config", "user.email", "ada@example.com"]).unwrap();
        git(&repo, ["add", "."]).unwrap();
        git(&repo, ["commit", "-qm", "Look"]).unwrap();
        let home = Home(bench.site.path("repo").parent().unwrap().to_owned());
        let store = home.stores().join("acme/api.git");
        let known = ["clone", "--quiet", "--bare", ".", store.to_str().unwrap()];
        git(&repo, known).unwrap();
        let account = match pays {
            Pays::AtAProvider => Account::at_provider("acme", KeyId::made_at(1), REAL),
            Pays::OnAPlan => Account::ChatGpt {
                id: "one".to_owned(),
                email: None,
            },
            Pays::WithAKey => Account::key(REAL),
        };
        Self {
            bench,
            home,
            account,
            key: Arc::new(Mutex::new(REAL.to_owned())),
        }
    }

    async fn starts(&self) -> Running {
        let bench = &self.bench;
        let person = PathBuf::from(std::env::var("HOME").unwrap());
        let program = PathBuf::from(env!("CARGO_BIN_EXE_mehd"));
        let agents =
            PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../agents");
        let agents = agents.canonicalize().unwrap();
        let packages = agents.join("node_modules").canonicalize().unwrap();
        let api = match bench.harness {
            Harness::Codex => &bench.openai.url,
            _ => &bench.anthropic.url,
        };
        let config = SandboxRuntimeConfig {
            home: self.home.clone(),
            program: program.clone(),
            agents: vec![agents, packages, bench.node.parent().unwrap().to_owned()],
            isolation: platform_backend(person.clone()),
            user_home: person,
            context: Arc::new(Owner {
                harness: bench.harness,
                account: self.account.clone(),
                key: self.key.clone(),
            }),
            internet: leads_to(over_tls(api).await),
        };
        let threads = bench.site.path("threads.db");
        let store = Store::open(&threads).unwrap();
        let on_host = Runners::new(self.home.clone(), program, bench.meh.clone());
        bench.runners.known.lock().unwrap().push(on_host.clone());
        let sandboxes = Arc::new(LocalSandboxProvider::new(config, Arc::new(Saved(threads))));
        let multi_runtime = MultiRuntime::new(on_host, sandboxes, bench.meh.clone());
        let attached = multi_runtime.attach_all(false).await.unwrap();
        let programs = Programs {
            openai: String::new(),
            installer: Arc::new(bench.installer()),
        };
        let (meh, agent_socket) = (bench.meh.clone(), bench.agent_socket.clone());
        let agents = Arc::new(Agents::new(
            programs,
            meh,
            agent_socket,
            multi_runtime.runtime(),
        ));
        let mut sign_in = bench.sign_in.clone();
        sign_in.plan = bench
            .on_a_chatgpt_plan
            .then(|| mehd::adapter::Catalog::plan(&*agents, A_CHATGPT_PLAN));
        mehd::adapter::Catalog::set_profile(&*agents, bench.profile, bench.harness, sign_in);
        let mut acked = BTreeMap::new();
        for thread in store.reads().all().unwrap().into_keys() {
            let run = store.local(thread).unwrap().run;
            acked.extend(run.map(|run| (thread, (run.id, run.acked))));
        }
        let runtime = multi_runtime.runtime();
        let limits = Limits::default();
        let worker = Worker::start_with_attached(store, agents, runtime, limits, attached);
        multi_runtime
            .begin_all(acked, mehd::runner::TokenBundle::default(), None)
            .await;
        Running {
            multi_runtime,
            worker: worker.unwrap(),
        }
    }

    fn all_heard(&self) -> Vec<(String, String)> {
        let all = self.bench.anthropic.heard().into_iter();
        let all = all.chain(self.bench.openai.heard());
        all.map(|asked| (asked.paid_with, asked.request.to_string()))
            .collect()
    }
}

async fn works_in_a_sandbox(harness: Harness, pays: Pays) {
    let on_a_plan = pays == Pays::OnAPlan;
    needs_a_sandbox().await;
    let its = Sandboxed::new(harness, pays).await;
    let (kept, asked) = (its.key.clone(), its.bench.openai.account.clone());
    its.bench.mind().plans(
        "Fix it",
        vec![
            Box::new(move |_| {
                Does::runs(
                    harness,
                    "echo fixed > fix && git add fix && git commit -qm 'Fix it' && echo went well",
                )
            }),
            Box::new(move |_| {
                if on_a_plan {
                    *kept.lock().unwrap() = RENEWED.to_owned();
                    asked.lock().unwrap().key = RENEWED.to_owned();
                }
                Does::runs(harness, LOOKS_FOR_A_KEY)
            }),
            Box::new(|_| Does::uses("mcp__meh__user_notify", json!({"message": "from inside"}))),
            Box::new(|_| Does::Says("It works.".to_owned())),
        ],
    );
    let first = its.starts().await;
    let mut updates = first.worker.updates();
    let mut new = its.bench.new_thread("Fix it");
    let thread = new.id;
    let layout = SandboxLayout::for_thread(&its.home.sandboxes(), thread);
    new.sandbox = Some(NewSandbox {
        layout: layout.clone(),
        stores: its.home.stores(),
        git_proxy: None,
    });
    first.worker.create(new).await.unwrap();
    let end = ends(&mut updates).await;
    let log = first.worker.after(thread, 0, 100).unwrap();
    assert_eq!(end, TurnEnd::Finished, "{log:#?}");

    if harness == Harness::Codex && matches!(pays, Pays::OnAPlan | Pays::AtAProvider) {
        let staged = layout.models_file();
        let catalog: serde_json::Value = serde_json::from_slice(
            &std::fs::read(&staged)
                .expect("sandboxed Codex plan/provider launch stages a models catalog"),
        )
        .unwrap();
        let models = catalog["models"].as_array().unwrap();
        assert!(!models.is_empty());
        for model in models {
            assert_ne!(model.get("multi_agent_version"), Some(&json!("v2")));
            if let Some(modalities) = model.get("input_modalities").and_then(|v| v.as_array()) {
                assert!(!modalities.iter().any(|m| m == "audio"), "{model}");
            }
        }
        if pays == Pays::AtAProvider {
            assert!(
                models
                    .iter()
                    .any(|m| m["slug"].as_str().is_some_and(|s| s.starts_with("openai/"))),
                "provider catalog includes openai/ aliases"
            );
        }
    }

    let heard = its.all_heard();
    let last = &heard.last().unwrap().1;
    assert!(last.contains("went well"), "{last}");
    assert!(last.contains("HTTPS_PROXY="), "it looked: {last}");
    assert!(last.contains("Noted for the person."), "{last}");
    for (paid_with, asked) in &heard {
        assert!([REAL, RENEWED].iter().any(|key| paid_with.contains(key)));
        assert!(!asked.contains(REAL) && !asked.contains(RENEWED), "{asked}");
    }
    let paid_last = &heard.last().unwrap().0;
    assert_eq!(paid_last.contains(RENEWED), on_a_plan, "{paid_last}");
    let habitat = first.worker.habitat(thread).unwrap();
    let head = habitat.thread_branch_tip_or_saved_head().await.unwrap();
    let fix = git(
        &its.bench.site.path("repo"),
        ["show", &format!("{head}:fix")],
    );
    assert_eq!(fix.unwrap(), "fixed");

    first.multi_runtime.prepare_detach().await;
    first.worker.detach().await;
    first.multi_runtime.close_connections();
    drop(first);
    let next = its.starts().await;
    let mut updates = next.worker.updates();
    its.bench.say(&next.worker, thread, "$look again").await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let heard = its.all_heard();
    let (paid_with, asked) = heard.last().unwrap();
    assert!(
        asked.contains("It works."),
        "it goes on in the same session"
    );
    assert!(
        asked.contains(WHAT_LOOK_SAYS),
        "it has the project's: {asked}"
    );
    assert_eq!(paid_with.contains(RENEWED), on_a_plan);
    next.worker.stop().await;
    next.multi_runtime.shutdown_all().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn claude_code_works_in_a_sandbox_and_never_sees_its_key() {
    works_in_a_sandbox(Harness::ClaudeCode, Pays::WithAKey).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn codex_works_in_a_sandbox_and_never_sees_its_key() {
    works_in_a_sandbox(Harness::Codex, Pays::WithAKey).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn codex_works_in_a_sandbox_on_a_plan_thats_renewed_meanwhile() {
    works_in_a_sandbox(Harness::Codex, Pays::OnAPlan).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn claude_code_works_in_a_sandbox_on_a_shared_key() {
    works_in_a_sandbox(Harness::ClaudeCode, Pays::AtAProvider).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn codex_works_in_a_sandbox_on_a_shared_key() {
    works_in_a_sandbox(Harness::Codex, Pays::AtAProvider).await;
}
