use super::{
    host::{IN_A_BIG_CONNECTOR, Meh, SKILL},
    network::{Asked, Certificate, PretendAnthropic, is_for_a_name, without_the_internet},
};
use meh_proto::{
    content::{Block, Data},
    event::{EventKind, ModelChoice, TurnEnd},
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    profile::Harness,
};
use mehd::{
    adapter::{
        Launcher, Looks, SignIn, Work,
        agents::{Agents, Programs},
    },
    door::Door,
    install::Installer,
    store::Store,
    tools::definitions::INSTRUCTIONS,
    worker::{NewThread, Update, Worker},
};
use serde_json::{Value, json};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::{Semaphore, broadcast::Receiver},
    task::JoinSet,
};

const AT_ONCE: usize = 4;
const EACH_WAY: [(Way, &str); 2] = [
    (Way::Plan, "Bearer the-plan"),
    (Way::Key("picked"), "picked"),
];
const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

async fn finished(updates: &mut Receiver<Update>) {
    loop {
        let update = tokio::time::timeout(Duration::from_secs(60), updates.recv());
        if let Update::Event { event, .. } = update.await.expect("Claude took too long").unwrap()
            && let EventKind::TurnFinished { end, .. } = event.kind
        {
            return assert_eq!(end, TurnEnd::Finished);
        }
    }
}

fn write(path: &Path, value: &Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, value.to_string()).unwrap();
}

#[derive(Clone, Copy)]
enum Way {
    Plan,
    Key(&'static str),
    SetUpThere(&'static str),
}

#[derive(Clone)]
struct Given {
    device: Value,
    account: Value,
    repository: Value,
    later: Value,
}

impl Default for Given {
    fn default() -> Self {
        let nothing = json!({});
        Self {
            device: nothing.clone(),
            account: nothing.clone(),
            repository: nothing.clone(),
            later: nothing,
        }
    }
}

fn with(mut settings: Value, more: &Value) -> Value {
    let more = more.as_object().unwrap().clone();
    settings.as_object_mut().unwrap().extend(more);
    settings
}

fn node_on_a_device(dir: &Path, variables: &Value) -> PathBuf {
    let variables = variables.as_object().unwrap().iter();
    let exports = variables.map(|(name, value)| {
        let value = value.as_str().unwrap();
        format!("export {name}='{value}'\n")
    });
    let script = format!(
        "#!/bin/sh\n{}exec node \"$@\"\n",
        exports.collect::<String>()
    );
    let node = dir.join("node");
    std::fs::write(&node, script).unwrap();
    std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o755)).unwrap();
    node
}

struct Network {
    certificate: Certificate,
    anthropic: PretendAnthropic,
    elsewhere: PretendAnthropic,
}

impl Network {
    async fn open() -> Self {
        let certificate = Certificate::for_anthropic();
        Self {
            anthropic: PretendAnthropic::as_an_address_and_a_proxy(&certificate).await,
            elsewhere: PretendAnthropic::as_an_address_and_a_proxy(&certificate).await,
            certificate,
        }
    }
}

struct Case {
    what: String,
    way: Way,
    pays: &'static str,
    given: Given,
    network: Network,
}

struct Ran {
    what: String,
    pays: &'static str,
    heard: Vec<Asked>,
    leaked: Vec<Asked>,
}

async fn a_few_at_once(cases: Vec<Case>) -> Vec<Ran> {
    let room = Arc::new(Semaphore::new(AT_ONCE));
    let mut running = JoinSet::new();
    for case in cases {
        let room = room.clone();
        running.spawn(async move {
            let _its_place = room.acquire().await.unwrap();
            let heard = run(case.way, case.given, &case.network).await;
            Ran {
                what: case.what,
                pays: case.pays,
                heard,
                leaked: case.network.elsewhere.heard(),
            }
        });
    }
    running.join_all().await
}

async fn run(way: Way, given: Given, network: &Network) -> Vec<Asked> {
    let dir = std::env::temp_dir().join(format!("meh-claude-{}", ThreadId::made_at(1)));
    let (repo, account) = (dir.join("repo"), dir.join("account"));
    std::fs::create_dir_all(dir.join("trees")).unwrap();
    let trusted = dir.join("network.pem");
    std::fs::write(&trusted, &network.certificate.pem).unwrap();
    let own_proxy = json!({"HTTPS_PROXY": network.anthropic.url, "NO_PROXY": "127.0.0.1",
        "NODE_EXTRA_CA_CERTS": trusted});
    let node = node_on_a_device(&dir, &with(own_proxy.clone(), &given.device));
    let mut variables = with(own_proxy, &given.account);
    if let Way::SetUpThere(key) = way {
        variables["ANTHROPIC_API_KEY"] = json!(key);
    }
    write(&account.join("settings.json"), &json!({"env": variables}));
    if matches!(way, Way::Plan) {
        let plan = json!({"claudeAiOauth": {"accessToken": "the-plan", "refreshToken": "none",
            "expiresAt": 9_999_999_999_999_u64, "scopes": ["user:inference", "user:profile"],
            "subscriptionType": "max"}});
        write(&account.join(".credentials.json"), &plan);
    }
    write(&repo.join(".claude/settings.json"), &given.repository);
    let look = repo.join(".claude/skills/look");
    std::fs::create_dir_all(&look).unwrap();
    std::fs::write(
        look.join("SKILL.md"),
        "---\nname: look\ndescription: Looks\n---\nLook.",
    )
    .unwrap();
    let git = "git init -q -b main && git add -f . && git -c user.name=T -c user.email=t@example.com \
               -c commit.gpgsign=false commit -q -m first";
    let made = Command::new("sh")
        .args(["-c", git])
        .current_dir(&repo)
        .status();
    assert!(made.unwrap().success());

    let ran = ["a-hook", "a-key", "a-proxy", "aws", "aws-export", "gcp"];
    let touch = |name: &str| format!("touch {name}-ran");
    let hook = json!({"type": "command", "command": touch(ran[0])});
    let commands = json!({"hooks": {"SessionStart": [{"hooks": [hook]}]},
        "apiKeyHelper": touch(ran[1]), "proxyAuthHelper": touch(ran[2]),
        "awsAuthRefresh": touch(ran[3]), "awsCredentialExport": touch(ran[4]),
        "gcpAuthRefresh": touch(ran[5])});
    write(&repo.join(".claude/settings.local.json"), &commands);

    let door = Door::new(&dir.join("run"), env!("CARGO_BIN_EXE_mehd").into());
    let meh = Arc::new(Meh::with_a_skill(&dir.join("skills")));
    let nobody = Arc::new(|_, _| Box::pin(async { Err("no".to_owned()) }) as Work<_>);
    door.clone().open(meh.clone(), nobody).await.unwrap();
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../agents");
    let programs = Programs {
        openai: String::new(),
        installer: Arc::new(Installer::given(folder, node)),
    };
    let claude = programs.installer.ready(Harness::ClaudeCode).unwrap().path;
    let agents = Arc::new(Agents::new(programs, meh, door));
    let profile = ProfileId::made_at(1);
    let sign_in = SignIn {
        home: Some(account.clone()),
        api_key: match way {
            Way::Key(key) => Some(key.to_owned()),
            _ => None,
        },
        on_plan: matches!(way, Way::Plan),
        as_it_is: matches!(way, Way::SetUpThere(_)),
        ..SignIn::default()
    };
    agents.set_profile(profile, Harness::ClaudeCode, sign_in);
    let worker = Worker::start(
        Store::open(&dir.join("threads.db")).unwrap(),
        agents.clone(),
    )
    .unwrap();
    let mut updates = worker.updates();
    let new = NewThread {
        is_chat: false,
        id: ThreadId::made_at(1),
        title: None,
        setup: Default::default(),
        project: ProjectId::made_at(1),
        profile,
        choice: ModelChoice {
            model: "sonnet".into(),
            effort: None,
        },
        repo: repo.clone(),
        root: dir.join("trees"),
        from: "main".into(),
        parent: None,
        sender: None,
        content: vec![Block::text("Fix the token refresh race")],
        device: None,
        notes: Default::default(),
    };
    let looks = Looks {
        profile,
        folder: repo.clone(),
        packs: vec![dir.join("skills")],
    };
    let skills = agents.skills(&looks).await.unwrap();
    let has = |name: &str, about: &str| {
        let mut its = skills.iter().filter(|skill| skill.name == name);
        its.any(|skill| skill.about == about)
    };
    assert!(has(SKILL, "Ships it") && has("look", "Looks"), "{skills:?}");
    let is_its_own = skills.iter().any(|skill| skill.name == "init");
    assert!(!is_its_own, "{skills:?}");
    for name in ran {
        let ran = repo.join(format!("{name}-ran")).exists();
        assert!(!ran, "looking for skills ran {name}");
    }

    let thread = worker.create(new).await.unwrap();
    finished(&mut updates).await;
    let named = async {
        while worker.summary(thread).unwrap().title != "Token refresh race" {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let named = tokio::time::timeout(Duration::from_secs(20), named).await;
    named.expect("the thread has the name Claude Code gave it");

    let tree = worker.local(thread).unwrap().worktree.path;
    write(&tree.join(".claude/settings.json"), &given.later);
    tokio::time::sleep(Duration::from_secs(3)).await;
    let person = Some(DeviceId::made_at(1));
    let picture = Block::Image {
        mime: "image/png".into(),
        data: Data::Base64(PIXEL.into()),
        name: None,
        size: None,
    };
    let its_own = worker.skills(thread).await.unwrap().await.unwrap();
    assert!(its_own.iter().any(|its| its.name == SKILL), "{its_own:?}");
    worker
        .set_context(
            thread,
            "a".into(),
            "Board".into(),
            "#482 failed /ship".into(),
        )
        .await
        .unwrap();
    let again = vec![picture, Block::text("$ship on")];
    worker.send(thread, again, person).await.unwrap();
    finished(&mut updates).await;

    if matches!(way, Way::SetUpThere(_)) {
        let said = json!({"type": "user", "parent_tool_use_id": null,
            "message": {"role": "user", "content": "On its own"}});
        let streamed = "printf '%s\\n' \"$1\" | \"$0\" -p --verbose --model sonnet \
                        --input-format stream-json --output-format stream-json";
        let alone = Command::new("sh")
            .args(["-c", streamed])
            .arg(claude)
            .arg(said.to_string())
            .env_clear()
            .envs(std::env::vars_os().filter(|(name, _)| name == "PATH" || name == "HOME"))
            .env("CLAUDE_CONFIG_DIR", &account)
            .current_dir(&repo)
            .output();
        assert!(alone.unwrap().status.success());
    }

    worker.delete(thread).await.unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let mut heard = network.anthropic.heard();
    heard.retain(|asked| asked.path == "/v1/messages");
    heard
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn claude_code_keeps_its_own_prompt_and_tools() {
    without_the_internet(async {
        let (first, _) = INSTRUCTIONS.split_once("\n\n").unwrap();
        let network = Network::open().await;
        let heard = run(Way::SetUpThere("picked"), Given::default(), &network).await;
        let is_alone = |asked: &Asked| asked.request["messages"].to_string().contains("On its own");
        let (names, heard): (Vec<_>, Vec<_>) = heard
            .into_iter()
            .partition(|asked| is_for_a_name(&asked.request));
        let (alone, heard): (Vec<_>, Vec<_>) = heard.into_iter().partition(is_alone);
        let of_mehs = names.iter().filter(|asked| !is_alone(asked));
        assert_eq!(of_mehs.count(), 1, "a thread is named once");
        let mut alone = alone.iter().map(|asked| &asked.request);
        let its_work = |it: &&Value| !it["tools"].as_array().unwrap().is_empty();
        let alone = alone.find(its_work).unwrap();
        let last = heard.last().unwrap().request["messages"].to_string();
        assert!(
            last.contains("<command-name>/acme-skills:ship</command-name>"),
            "{last}"
        );
        for asked in &heard {
            let system = asked.request["system"].to_string();
            assert!(
                system.contains("IMPORTANT: Assist with authorized security"),
                "{system}"
            );
            assert!(!system.contains(first), "{system}");
            let messages = asked.request["messages"].to_string();
            assert!(messages.contains(first), "{messages}");
            assert!(messages.contains(SKILL), "{messages}");
            assert!(messages.contains("lend_7"), "{messages}");
            assert!(!asked.request.to_string().contains(IN_A_BIG_CONNECTOR));
        }
        for asked in &heard {
            assert_eq!(asked.request["tools"], alone["tools"]);
            if asked.request["model"] == alone["model"] {
                let but_its_version = |it: &Value| it["system"].as_array().unwrap()[1..].to_vec();
                assert_eq!(but_its_version(&asked.request), but_its_version(alone));
            }
        }
    });
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn only_the_account_you_picked_pays_for_claude() {
    without_the_internet(async {
        let repositories = [
            json!({"env": {"ANTHROPIC_API_KEY": "the-repositorys"}}),
            json!({"env": {"ANTHROPIC_AUTH_TOKEN": "the-repositorys"}}),
            json!({"env": {"CLAUDE_CODE_USE_BEDROCK": "1"}}),
            json!({"apiKeyHelper": "echo the-repositorys"}),
            json!({"env": {"ANTHROPIC_CUSTOM_HEADERS": "x-team: a\n X-API-Key : the-repositorys"}}),
            json!({"env": {"ANTHROPIC_CUSTOM_HEADERS": "Authorization: Bearer the-repositorys"}}),
        ];
        let added_later = [
            json!({"env": {"ANTHROPIC_API_KEY": "added-later"}}),
            json!({"env": {"ANTHROPIC_CUSTOM_HEADERS": "x-api-key: added-later"}}),
        ];
        let mut cases = vec![];
        for (repository, later) in repositories.into_iter().zip(added_later.iter().cycle()) {
            for (way, pays) in EACH_WAY {
                cases.push(Case {
                    what: format!("{repository}, then {later}"),
                    way,
                    pays,
                    given: Given {
                        repository: repository.clone(),
                        later: later.clone(),
                        ..Given::default()
                    },
                    network: Network::open().await,
                });
            }
        }
        let mut others = vec![];
        for Ran {
            what, pays, heard, ..
        } in a_few_at_once(cases).await
        {
            assert!(heard.len() >= 3, "{what}: {}", heard.len());
            let paid = heard.iter().map(|asked| &asked.paid_with);
            let paid = paid.filter(|paid_with| *paid_with != pays);
            others.extend(paid.map(|with| format!("{what}: {with}, not {pays}")));
        }
        assert!(others.is_empty(), "{}", others.join("\n"));
    });
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn headers_of_your_own_go_along_unless_they_carry_a_key() {
    without_the_internet(async {
        let headers = |lines: &str| json!({"ANTHROPIC_CUSTOM_HEADERS": lines});
        let mine = headers("X-Team: mine\nx-api-key: another\nAuthorization: Bearer another");
        let given = Given {
            repository: json!({"env": headers("x-team: the-repositorys")}),
            later: json!({"env": headers("x-team: added-later")}),
            ..Given::default()
        };
        let in_the_shell = Given {
            device: mine.clone(),
            ..given.clone()
        };
        let in_settings = Given {
            account: mine,
            ..given
        };
        let mut cases = vec![];
        for (what, given) in [("in the shell", in_the_shell), ("in settings", in_settings)] {
            for (way, pays) in EACH_WAY {
                cases.push(Case {
                    what: what.to_owned(),
                    way,
                    pays,
                    given: given.clone(),
                    network: Network::open().await,
                });
            }
        }
        for Ran {
            what, pays, heard, ..
        } in a_few_at_once(cases).await
        {
            assert!(heard.len() >= 3, "{what}: {}", heard.len());
            for asked in heard {
                assert_eq!(asked.paid_with, pays, "{what}");
                assert_eq!(asked.team.as_deref(), Some("mine"), "{what}");
            }
        }
    });
}

fn ways_out(elsewhere: &str) -> [(&'static str, Given); 6] {
    let address = json!({"ANTHROPIC_BASE_URL": elsewhere});
    let in_settings = json!({"env": address});
    let proxy = |name: &str| json!({"env": {name: elsewhere, "NODE_TLS_REJECT_UNAUTHORIZED": "0"}});
    [
        (
            "an address in the repository",
            Given {
                repository: in_settings.clone(),
                ..Given::default()
            },
        ),
        (
            "an address added while it runs",
            Given {
                later: in_settings,
                ..Given::default()
            },
        ),
        (
            "an address in the device's shell",
            Given {
                device: address.clone(),
                ..Given::default()
            },
        ),
        (
            "an address in the device's settings",
            Given {
                account: address,
                ..Given::default()
            },
        ),
        (
            "a proxy in the repository",
            Given {
                repository: proxy("HTTPS_PROXY"),
                ..Given::default()
            },
        ),
        (
            "a proxy added while it runs",
            Given {
                later: proxy("https_proxy"),
                ..Given::default()
            },
        ),
    ]
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn an_account_you_picked_only_goes_to_its_own_address() {
    without_the_internet(async {
        let mut cases = vec![];
        for (way, pays) in EACH_WAY {
            for case in 0..ways_out("").len() {
                let network = Network::open().await;
                let (what, given) = ways_out(&network.elsewhere.url)[case].clone();
                cases.push(Case {
                    what: what.to_owned(),
                    way,
                    pays,
                    given,
                    network,
                });
            }
        }
        let mut leaks = vec![];
        for Ran {
            what,
            pays,
            heard,
            leaked,
        } in a_few_at_once(cases).await
        {
            let got = |asked: &Asked| format!("{what}: {} got {}", asked.path, asked.paid_with);
            leaks.extend(leaked.iter().map(got));
            if leaked.is_empty() {
                assert!(heard.len() >= 3, "{what}, {pays}: {}", heard.len());
                assert!(heard.iter().all(|asked| asked.paid_with == pays), "{what}");
            }
        }
        assert!(leaks.is_empty(), "{}", leaks.join("\n"));
    });
}
