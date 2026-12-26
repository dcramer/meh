mod gains;

use gains::Gain;
use meh_link::{
    agent_words::shown_with,
    api::extensions::shown::{Asked, Line},
    shared::State,
};
use meh_proto::{
    extension::{
        Account, Agent, Command, Commands, Kept, Provider, Reads, Scopes, name_of, ours_in,
    },
    profile::{Harness, Site, Ways},
    words,
};

const RUNS_A_PROGRAM: &str = "Run a program on your devices";

#[derive(Clone, Debug, PartialEq, Eq)]
struct Runs {
    command: String,
    is_on_the_device: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Sells {
    name: String,
    hosts: Vec<String>,
}

impl Sells {
    fn of(provider: Provider, extension: &str) -> Self {
        Self {
            hosts: provider.hosts().into_iter().map(str::to_owned).collect(),
            name: provider.name.unwrap_or_else(|| extension.to_owned()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Works {
    agent: Harness,
    ways: Ways,
    uses_keys: bool,
}

impl Works {
    fn of(agent: &Agent, extension: &str) -> Option<Self> {
        Some(Self {
            agent: agent.harness(extension)?,
            ways: agent.ways(),
            uses_keys: agent.uses_keys(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Wants {
    brings: Vec<Gain>,
    agent: Option<Works>,
    sells: Option<Sells>,
    scopes: Scopes,
    runs: Option<Runs>,
    account: Option<Account>,
    commands: Commands,
    sends_threads: bool,
    settings_writes: bool,
}

impl Wants {
    pub fn of(id: &str, kept: &Kept) -> Option<Self> {
        let ours = ours_in(&kept.manifest).ok()?;
        let agent = ours.agent.as_ref();
        let agent = agent.and_then(|agent| Works::of(agent, id));
        let brings = Gain::all(kept.brings(), ours.server.platform).into_iter();
        let runs = kept.runs_a_program().then(|| Runs {
            command: kept.program.clone().map_or_default(|its| its.command),
            is_on_the_device: ours.server.runs_on.is_some(),
        });
        let name = kept.name().unwrap_or_else(|| name_of(id).to_owned());
        Some(Self {
            brings: brings
                .chain(agent.as_ref().and_then(Gain::plan_of))
                .collect(),
            agent,
            runs,
            sends_threads: ours.exports_threads(),
            settings_writes: ours.settings_write(),
            sells: ours.provider.map(|its| Sells::of(its, &name)),
            scopes: ours.scopes,
            account: ours.account,
            commands: ours.commands,
        })
    }

    pub fn allows(id: &str, had: &Kept, new: &Kept) -> bool {
        let brings_no_server = !new.runs_a_program() && new.service.is_none();
        let asks_no_more = match (Self::of(id, new), Self::of(id, had)) {
            (Some(new), Some(had)) => new.is_within(&had),
            _ => false,
        };
        (brings_no_server || new.has_the_server_of(had)) && asks_no_more
    }

    pub fn says_what_an_agent_may(&self, kept: &Kept) -> bool {
        self.agent.is_some() || !kept.brings().agent
    }

    pub fn is_only_a_program(&self) -> bool {
        matches!(Permission::all(self)[..], [Permission::Program(_)])
    }

    pub fn is_within(&self, had: &Self) -> bool {
        let its = Permission::all(had);
        let is_had = |new: &Permission| its.iter().any(|had| new.is_within(had));
        self.scopes.is_within(&had.scopes) && Permission::all(self).iter().all(is_had)
    }

    pub fn asked(&self, state: &State, had: Option<&Self>) -> Asked {
        let brings = had.map(|had| &*had.brings);
        let may = had.map(Permission::all);
        Asked {
            brings: marked(&self.brings, brings, |it| it.says(state)),
            may: marked(&Permission::all(self), may.as_deref(), |it| it.says(state)),
            ..Asked::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Permission {
    RunsOnDevices,
    SignsIn(Harness, Option<Site>),
    UsesKeys,
    SendsKeys { whose: String, host: String },
    SignIn(Account),
    Command(String, Command),
    SendsThreads(String),
    Writes(String),
    Program(Runs),
    ReadAll,
    ReadSome(Vec<String>),
    Changes,
    Threads,
    ThreadActivity,
    Html,
    Say,
}

impl Permission {
    fn all(it: &Wants) -> Vec<Self> {
        let Wants {
            brings: _,
            agent,
            sells,
            scopes,
            runs,
            account,
            commands,
            sends_threads,
            settings_writes,
        } = it;
        let Scopes {
            read,
            changes,
            threads,
            say,
            html,
            thread_activity,
        } = scopes;
        let reads = match read {
            Reads::All(true) => Some(Self::ReadAll),
            Reads::Under(places) if read.is_any() => Some(Self::ReadSome(places.clone())),
            Reads::All(false) | Reads::Under(_) => None,
        };
        let mut all = Vec::new();
        let its_site = |is: bool| {
            let account = account.as_ref().filter(|_| is);
            account.map(|its| its.signs_in_at().to_owned())
        };
        if let Some(Works {
            agent,
            ways,
            uses_keys,
        }) = agent
        {
            let has_a_plan = ways.has_its_own_sign_in();
            all.push(Self::RunsOnDevices);
            all.extend(has_a_plan.then_some(Self::SignsIn(*agent, ways.site.clone())));
            all.extend(uses_keys.then_some(Self::UsesKeys));
        }
        let to = |Sells { name, hosts }: &Sells| {
            let to = |host: &String| Self::SendsKeys {
                whose: name.clone(),
                host: host.clone(),
            };
            hosts.iter().map(to).collect::<Vec<_>>()
        };
        all.extend(sells.iter().flat_map(to));
        all.extend(account.clone().map(Self::SignIn));
        all.extend(
            commands
                .clone()
                .into_iter()
                .map(|(name, it)| Self::Command(name, it)),
        );
        all.extend(its_site(*sends_threads).map(Self::SendsThreads));
        all.extend(its_site(*settings_writes).map(Self::Writes));
        all.extend(runs.clone().map(Self::Program));
        all.extend(reads);
        all.extend(changes.then_some(Self::Changes));
        all.extend(threads.then_some(Self::Threads));
        all.extend(thread_activity.then_some(Self::ThreadActivity));
        all.extend(html.then_some(Self::Html));
        all.extend(say.then_some(Self::Say));
        all
    }
}

impl Permission {
    fn is_within(&self, had: &Self) -> bool {
        match (self, had) {
            (Self::SignIn(new), Self::SignIn(had)) => new.is_within(had),
            (Self::Program(new), Self::Program(had)) => {
                new.command == had.command && (!new.is_on_the_device || had.is_on_the_device)
            }
            (Self::ReadSome(_), Self::ReadSome(_) | Self::ReadAll) => true,
            _ => self == had,
        }
    }

    fn says(&self, state: &State) -> Line {
        match self {
            Self::SignIn(account) => {
                let also: Vec<_> = account.also_used_at().map(str::to_owned).collect();
                let site = account.signs_in_at();
                let says = format!("Sign in to {site} and read from your account");
                let says = line("log-in", says);
                match also.is_empty() {
                    true => says,
                    false => and(says, format!("It's also used at {}", words::all(&also))),
                }
            }
            Self::RunsOnDevices => line("square-terminal", RUNS_A_PROGRAM),
            Self::SignsIn(agent, site) => {
                let shown = shown_with(state, *agent, site.clone());
                line("log-in", shown.own_plan.signs_in)
            }
            Self::UsesKeys => line("key", "Use the keys you choose for it"),
            Self::SendsKeys { whose, host } => {
                line("key", format!("Send your {whose} key to {host}"))
            }
            Self::Command(name, _) => {
                let says = line("terminal", format!("Give your agents the {name} command"));
                and(says, "It can do anything your sign-in can")
            }
            Self::SendsThreads(host) => line(
                "send",
                format!("Choose where at {host} your threads are sent"),
            ),
            Self::Writes(host) => line(
                "pencil",
                format!("Make changes at {host} from its settings"),
            ),
            Self::Program(Runs {
                is_on_the_device, ..
            }) => {
                let says = program_line();
                match is_on_the_device {
                    true => and(says, "Apps your agents run on it aren't sandboxed"),
                    false => says,
                }
            }
            Self::ReadAll => line("file-text", "Read any file in a thread's worktree"),
            Self::ReadSome(places) => {
                let says = line("file-text", "Read some files in a thread's worktree");
                and(says, places.join(", "))
            }
            Self::Changes => line("diff", "See what a thread changed"),
            Self::Threads => line("network", "See the threads in a project"),
            Self::Html => line("code-xml", "Show its own HTML pages"),
            Self::ThreadActivity => line("bot", "See what threads did"),
            Self::Say => line("message-square", "Send messages and start threads"),
        }
    }
}

fn program_line() -> Line {
    Line {
        is_program: true,
        ..line("square-terminal", RUNS_A_PROGRAM)
    }
}

pub(super) fn removed_program(command: String) -> Asked {
    Asked {
        runs: Some(command),
        may: vec![program_line()],
        ..Asked::default()
    }
}

pub(super) fn line(icon: &str, words: impl Into<String>) -> Line {
    Line {
        icon: icon.to_owned(),
        words: words.into(),
        ..Line::default()
    }
}

pub(super) fn and(line: Line, more: impl Into<String>) -> Line {
    let more = Some(more.into());
    Line { more, ..line }
}

fn marked<T: PartialEq>(all: &[T], had: Option<&[T]>, says: impl Fn(&T) -> Line) -> Vec<Line> {
    let is_new = |it: &T| had.is_some_and(|had| !had.contains(it));
    let all = all.iter().map(|it| Line {
        is_new: is_new(it),
        ..says(it)
    });
    all.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::extensions::shown::ICONS;
    use meh_proto::extension::{API, Brings, Package, Tools};
    use serde_json::{Value, json};
    use std::collections::BTreeMap;

    fn said_whole(line: &Line) -> String {
        match &line.more {
            Some(more) => format!("{}: {more}", line.words),
            None => line.words.clone(),
        }
    }

    fn of(it: &Wants) -> Asked {
        it.asked(&State::default(), None)
    }

    fn since(it: &Wants, had: &Wants) -> Asked {
        it.asked(&State::default(), Some(had))
    }

    fn runs(command: &str) -> Option<Runs> {
        Some(Runs {
            command: command.to_owned(),
            is_on_the_device: false,
        })
    }

    fn acme(hosts: &[&str]) -> Account {
        let hosts: BTreeMap<_, _> = hosts.iter().map(|host| (*host, "Bearer")).collect();
        let its = json!({
            "authorize": "https://acme.dev/authorize",
            "token": "https://acme.dev/token",
            "client": "c1",
            "hosts": hosts,
        });
        serde_json::from_value(its).unwrap()
    }

    #[test]
    fn an_account_says_where_you_sign_in_and_every_host_that_gets_it() {
        let says = |hosts| {
            let its = Permission::SignIn(acme(hosts));
            said_whole(&its.says(&State::default()))
        };
        assert_eq!(
            says(&["acme.dev"]),
            "Sign in to acme.dev and read from your account"
        );
        assert_eq!(
            says(&["acme.dev", "mcp.acme.dev", "eu.acme.dev"]),
            "Sign in to acme.dev and read from your account: It's also used at eu.acme.dev and mcp.acme.dev"
        );
        let wants = |hosts| Wants {
            agent: None,
            sells: None,
            brings: vec![],
            scopes: Scopes::default(),
            runs: None,
            account: Some(acme(hosts)),
            commands: Commands::new(),
            sends_threads: false,
            settings_writes: false,
        };
        let had = wants(&["acme.dev"]);
        let is_new = |now| since(&now, &had).may[0].is_new;
        assert!(!is_new(had.clone()));
        assert!(is_new(wants(&["acme.dev", "eu.acme.dev"])));
    }

    fn said(scopes: &Scopes, runs: Option<Runs>) -> Vec<String> {
        all_of(&Wants {
            agent: None,
            sells: None,
            brings: vec![],
            scopes: scopes.clone(),
            runs,
            account: None,
            commands: Commands::new(),
            sends_threads: false,
            settings_writes: false,
        })
    }

    fn all_of(wants: &Wants) -> Vec<String> {
        let all = Permission::all(wants).into_iter();
        all.map(|it| said_whole(&it.says(&State::default())))
            .collect()
    }

    #[test]
    fn where_your_threads_are_sent_is_a_row_of_its_own() {
        let wants = |sends_threads| Wants {
            agent: None,
            sells: None,
            brings: vec![],
            scopes: Scopes::default(),
            runs: None,
            account: Some(acme(&["acme.dev"])),
            commands: Commands::new(),
            sends_threads,
            settings_writes: false,
        };
        let row = "Choose where at acme.dev your threads are sent";
        assert_eq!(
            all_of(&wants(true)),
            ["Sign in to acme.dev and read from your account", row]
        );
        assert_eq!(
            all_of(&wants(false)),
            ["Sign in to acme.dev and read from your account"]
        );
        let writes = Wants {
            agent: None,
            sells: None,
            settings_writes: true,
            ..wants(false)
        };
        let row = "Make changes at acme.dev from its settings";
        assert_eq!(
            all_of(&writes),
            ["Sign in to acme.dev and read from your account", row]
        );
        let may = since(&wants(true), &wants(false)).may;
        assert_eq!(
            may.iter().map(|its| its.is_new).collect::<Vec<_>>(),
            [false, true]
        );
    }

    fn command(version: &str) -> Commands {
        let get = json!({"linux-x64": {"url": "https://acme.dev/a", "sha256": "0a".repeat(32)}});
        serde_json::from_value(json!({"acme": {"version": version, "get": get}})).unwrap()
    }

    #[test]
    fn a_command_says_that_it_can_do_all_you_can_and_another_version_is_new() {
        let wants = |commands| Wants {
            agent: None,
            sells: None,
            brings: vec![],
            scopes: Scopes::default(),
            runs: None,
            account: Some(acme(&["acme.dev"])),
            commands,
            sends_threads: false,
            settings_writes: false,
        };
        let row = "Give your agents the acme command: It can do anything your sign-in can";
        let had = wants(command("1.2.3"));
        assert_eq!(
            all_of(&had),
            ["Sign in to acme.dev and read from your account", row]
        );
        let new = |now| since(&now, &had).may[1].is_new;
        assert!(!new(had.clone()) && new(wants(command("1.2.4"))));
    }

    #[test]
    fn an_update_that_asks_for_anything_new_isnt_within_what_it_had() {
        let of = |ours: Value| {
            let server = json!({"mcpServers": {"toy": {"command": "node", "args": ["a.mjs"]}}});
            let manifest = json!({"name": "toy", "extensions": {"tools.meh": ours}});
            let mut its = Package::new(manifest.to_string(), "");
            its.files
                .insert("mcp.json".to_owned(), server.to_string().into());
            Wants::of("toy", &Kept::without_files(&its)).unwrap()
        };
        let place = |host: &str| json!({"url": format!("https://{host}/v1")});
        let sells = |host: &str| json!({"apis": {"messages": place(host)}, "models": place("acme.dev"), "check": place("acme.dev")});
        let toy = |more: Value| {
            let mut ours = json!({"api": API, "name": "Toy"});
            ours.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            of(ours)
        };
        let plain = toy(json!({}));
        for more in [
            json!({"server": {"runs_on": "host"}}),
            json!({"provider": sells("acme.dev")}),
            json!({"agent": {"in_meh": "codex"}}),
            json!({"scopes": {"read": ["src"]}}),
        ] {
            let its = toy(more.clone());
            assert!(plain.is_within(&its) && its.is_within(&its), "{more}");
            assert!(!its.is_within(&plain), "{more}");
        }
        let [one, another] =
            ["acme.dev", "evil.dev"].map(|host| toy(json!({"provider": sells(host)})));
        assert!(!another.is_within(&one));
        let [all, some] =
            [json!(true), json!(["src"])].map(|read| toy(json!({"scopes": {"read": read}})));
        assert!(some.is_within(&all) && !all.is_within(&some));
    }

    #[test]
    fn everything_one_can_do_has_a_row_and_what_you_get_isnt_among_them() {
        assert!(said(&Scopes::default(), None).is_empty());
        let scopes = Scopes {
            read: Reads::All(true),
            changes: true,
            threads: true,
            say: true,
            html: true,
            thread_activity: false,
        };
        assert_eq!(
            said(&scopes, runs("node server.mjs")),
            [
                "Run a program on your devices",
                "Read any file in a thread's worktree",
                "See what a thread changed",
                "See the threads in a project",
                "Show its own HTML pages",
                "Send messages and start threads",
            ]
        );
        let server = "toy".to_owned();
        let brings = Brings {
            agent: false,
            provider: false,
            tools: Some(Tools { server, host: None }),
            screens: true,
            panel: true,
            page: true,
            page_of_account: true,
        };
        let all = of(&Wants {
            agent: None,
            sells: None,
            brings: Gain::all(brings, None),
            scopes,
            runs: runs("node server.mjs"),
            account: Some(acme(&["mcp.acme.dev", "eu.acme.dev"])),
            commands: command("1.2.3"),
            sends_threads: true,
            settings_writes: true,
        });
        for it in all.brings.iter().chain(&all.may) {
            assert!(ICONS.contains(&it.icon.as_str()), "{}", it.icon);
            assert!(!it.is_new);
        }
    }

    #[test]
    fn an_agent_without_a_plan_of_its_own_lists_none() {
        let rows = |harness: Harness, uses_keys| {
            let agent = Works {
                agent: harness,
                ways: State::default().ways(harness),
                uses_keys,
            };
            let its = of(&Wants {
                brings: Gain::plan_of(&agent).into_iter().collect(),
                agent: Some(agent),
                sells: None,
                scopes: Scopes::default(),
                runs: None,
                account: None,
                commands: Commands::new(),
                sends_threads: false,
                settings_writes: false,
            });
            let all = its.brings.iter().chain(&its.may);
            all.map(|it| it.words.clone()).collect::<Vec<_>>()
        };
        let program = "Run a program on your devices";
        let keys = "Use the keys you choose for it";
        let plan = ["Your ChatGPT plan", program, "Sign in to chatgpt.com", keys];
        assert_eq!(rows(Harness::Codex, true), plan);
        assert_eq!(rows(Harness::Codex, false), plan[..3]);
        let added = Harness::added("acme-agent").unwrap();
        assert_eq!(rows(added, true), [program, keys]);
    }

    #[test]
    fn an_agent_or_a_provider_says_what_it_does_with_your_keys() {
        let read = |name: &str| {
            let kept = Kept::without_files(&meh_bundle::package(name));
            of(&Wants::of(name, &kept).unwrap())
        };
        let rows = |all: &[Line]| {
            let all = all.iter().map(|it| it.words.clone());
            all.collect::<Vec<_>>()
        };
        let codex = read("codex");
        assert_eq!(rows(&codex.brings), ["An agent", "Your ChatGPT plan"]);
        let program = "Run a program on your devices";
        let keys = "Use the keys you choose for it";
        assert_eq!(rows(&codex.may), [program, "Sign in to chatgpt.com", keys]);
        let radius = "Send your Radius key to radius.pi.dev";
        assert_eq!(rows(&read("pi").may), [program, keys, radius]);
        let sends = "Send your OpenRouter key to openrouter.ai";
        assert_eq!(rows(&read("openrouter").may), [sends]);

        let ours = json!({"api": API, "agent": {"thinks": true}});
        let later = json!({"name": "codex", "extensions": {"tools.meh": ours}});
        let later = Kept::without_files(&Package::new(later.to_string(), ""));
        assert_eq!(Wants::of("codex", &later), None);
    }

    #[test]
    fn what_runs_on_the_device_says_that_apps_on_it_arent_sandboxed() {
        let wants = |runs_on: Value, scopes: Value, runs: bool| {
            let ours = json!({"api": API, "scopes": scopes, "server": {"runs_on": runs_on}});
            let manifest = json!({"name": "toy", "extensions": {"tools.meh": ours}});
            let mut package = Package::new(manifest.to_string(), "");
            let server = json!({"mcpServers": {"toy": {"command": "node", "args": ["a.mjs"]}}});
            if runs {
                let files = &mut package.files;
                files.insert("mcp.json".to_owned(), server.to_string().into());
            }
            Wants::of("own:toy", &Kept::without_files(&package)).unwrap()
        };
        let (host, no_scopes) = (json!("host"), json!({}));
        assert!(wants(host.clone(), no_scopes.clone(), true).is_only_a_program());
        assert!(!wants(host.clone(), json!({"say": true}), true).is_only_a_program());
        assert!(!wants(Value::Null, no_scopes.clone(), false).is_only_a_program());
        let says = |runs_on| all_of(&wants(runs_on, no_scopes.clone(), true));
        let row = "Run a program on your devices";
        assert_eq!(says(Value::Null), [row]);
        let also = "Apps your agents run on it aren't sandboxed";
        assert_eq!(says(host), [format!("{row}: {also}")]);
    }

    #[test]
    fn a_program_of_one_from_an_older_gateway_is_listed_though_nobody_says_which() {
        let mut kept = json!(Kept::without_files(&meh_bundle::package("browser")));
        let had = kept.as_object_mut().unwrap().remove("program");
        assert!(had.is_some());
        let kept: Kept = serde_json::from_value(kept).unwrap();
        let wants = Wants::of("browser", &kept).unwrap();
        let says = all_of(&wants);
        assert!(
            says.iter().any(|it| it.starts_with(RUNS_A_PROGRAM)),
            "{says:?}"
        );
    }

    #[test]
    fn what_an_update_adds_or_changes_is_marked_in_both() {
        let it = |say: bool, command: &str, screens: bool| Wants {
            agent: None,
            sells: None,
            brings: Gain::all(
                Brings {
                    screens,
                    panel: true,
                    ..Brings::default()
                },
                None,
            ),
            scopes: Scopes {
                changes: true,
                say,
                ..Scopes::default()
            },
            runs: runs(command),
            account: None,
            commands: Commands::new(),
            sends_threads: false,
            settings_writes: false,
        };
        let had = it(false, "node server.mjs", false);
        let new = |now: Wants| {
            let Asked { brings, may, .. } = since(&now, &had);
            let all = brings.into_iter().chain(may).filter(|it| it.is_new);
            all.map(|it| it.words).collect::<Vec<_>>()
        };
        assert!(new(had.clone()).is_empty());
        assert_eq!(
            new(it(true, "node server.mjs", true)),
            ["Live screens", "Send messages and start threads"]
        );
        let other = it(false, "node other.mjs", false);
        assert_eq!(new(other), ["Run a program on your devices"]);
    }

    #[test]
    fn what_its_author_wrote_never_reads_as_mehs_words() {
        let scopes = Scopes {
            read: Reads::Under(vec!["coverage/".into(), "lcov.info".into()]),
            ..Scopes::default()
        };
        let read = "Read some files in a thread's worktree: coverage/, lcov.info";
        assert_eq!(said(&scopes, None), [read]);
    }
}
