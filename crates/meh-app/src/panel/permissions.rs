mod gains;

use crate::{
    look::look,
    rows::{CORNER, panel},
    ui,
};
use gains::Gain;
use gpui_kit::*;
use meh_client::{harness::shown_with, words};
use meh_link::{api::extensions::OfferedExtension, shared::State};
use meh_proto::{
    extension::{
        API, Account, Agent, Command, Commands, Kept, Needs, Provider, Reads, Scopes, ours_in,
    },
    profile::{Harness, Site, Ways},
};
use serde::Deserialize as _;
use serde_json::Value;

const RUNS_A_PROGRAM: &str = "Run a program on your devices";
const COLUMN: Pixels = px(220.);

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
    pub fn of_kept(id: &str, kept: &Kept) -> Option<Self> {
        let ours = ours_in(&kept.manifest).ok()?;
        let agent = ours.agent.as_ref();
        let agent = agent.and_then(|agent| Works::of(agent, id));
        let brings = Gain::all(kept.brings(), ours.needs).into_iter();
        let name = ours.shown_as().name.clone();
        Some(Self {
            brings: brings
                .chain(agent.as_ref().and_then(Gain::plan_of))
                .collect(),
            agent,
            sells: ours.provider.map(|its| Sells::of(its, &name)),
            scopes: ours.scopes,
            runs: kept.runs_a_program().then(|| Runs {
                command: kept.program.clone().map_or_default(|its| its.command),
                is_on_the_device: ours.on_device,
            }),
            account: ours.account,
            commands: ours.commands,
            sends_threads: ours.sends_threads,
            settings_writes: ours.settings_writes,
        })
    }

    pub fn of_an_offer(offer: &OfferedExtension) -> Option<Self> {
        let scopes = match &offer.scopes {
            Value::Null => Some(Scopes::default()),
            scopes => Scopes::deserialize(scopes).ok(),
        };
        let needs = offer.needs.as_deref().and_then(Needs::named);
        let agent = match &offer.agent {
            Value::Null => None,
            agent => {
                let agent = Agent::deserialize(agent).ok()?;
                Some(Works::of(&agent, &offer.extension)?)
            }
        };
        let sells = match &offer.provider {
            Value::Null => None,
            provider => Some(Sells::of(
                Provider::deserialize(provider).ok()?,
                &offer.name,
            )),
        };
        let brings = Gain::all(offer.brings.clone(), needs).into_iter();
        let brings = brings
            .chain(agent.as_ref().and_then(Gain::plan_of))
            .collect();
        let runs = offer.runs.clone().map(|command| Runs {
            command,
            is_on_the_device: offer.on_device,
        });
        let account = match &offer.account {
            Value::Null => None,
            account => Some(Account::deserialize(account).ok()?),
        };
        let commands = match &offer.commands {
            Value::Null => Commands::new(),
            commands => Commands::deserialize(commands).ok()?,
        };
        let knows_needs = |needs: &String| Needs::named(needs).is_some();
        let is_known = offer.api <= API && offer.needs.iter().all(knows_needs);
        let scopes = scopes.filter(|_| is_known);
        scopes.map(|scopes| Self {
            brings,
            agent,
            sells,
            scopes,
            runs,
            account,
            commands,
            sends_threads: offer.sends_threads,
            settings_writes: offer.settings_writes,
        })
    }

    pub fn is_only_a_program(&self) -> bool {
        matches!(Permission::all(self)[..], [Permission::Program(_)])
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
        all.extend(say.then_some(Self::Say));
        all
    }
}

impl Permission {
    fn says(&self, state: &State) -> Says {
        match self {
            Self::SignIn(account) => {
                let also: Vec<_> = account.also_used_at().map(str::to_owned).collect();
                let site = account.signs_in_at();
                let says = format!("Sign in to {site} and read from your account");
                let says = Says::new("log-in", says);
                match also.is_empty() {
                    true => says,
                    false => says.which(format!("It's also used at {}", words::all(&also))),
                }
            }
            Self::RunsOnDevices => Says::new("square-terminal", RUNS_A_PROGRAM),
            Self::SignsIn(agent, site) => {
                let shown = shown_with(state, *agent, site.clone());
                Says::new("log-in", shown.own_plan.signs_in)
            }
            Self::UsesKeys => Says::new("key", "Use the keys you choose for it"),
            Self::SendsKeys { whose, host } => {
                Says::new("key", format!("Send your {whose} key to {host}"))
            }
            Self::Command(name, _) => {
                Says::new("terminal", format!("Give your agents the {name} command"))
                    .which("It can do anything your sign-in can".to_owned())
            }
            Self::SendsThreads(host) => Says::new(
                "send",
                format!("Choose where at {host} your threads are sent"),
            ),
            Self::Writes(host) => Says::new(
                "pencil",
                format!("Make changes at {host} from its settings"),
            ),
            Self::Program(Runs {
                is_on_the_device, ..
            }) => {
                let says = Says::new("square-terminal", RUNS_A_PROGRAM);
                match is_on_the_device {
                    true => says.which("Apps your agents run on it aren't sandboxed".to_owned()),
                    false => says,
                }
            }
            Self::ReadAll => Says::new("file-text", "Read any file in a thread's worktree"),
            Self::ReadSome(places) => {
                Says::new("file-text", "Read some files in a thread's worktree")
                    .which(places.join(", "))
            }
            Self::Changes => Says::new("diff", "See what a thread changed"),
            Self::Threads => Says::new("network", "See the threads in a project"),
            Self::Say => Says::new("message-square", "Send messages and start threads"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Says {
    icon: &'static str,
    words: SharedString,
    which: Option<String>,
}

impl Says {
    fn new(icon: &'static str, words: impl Into<SharedString>) -> Self {
        Self {
            icon,
            words: words.into(),
            which: None,
        }
    }

    fn which(self, which: String) -> Self {
        Self {
            which: Some(which),
            ..self
        }
    }

    fn render(self, is_new: bool, cx: &App) -> Div {
        let icon = ui::icon(self.icon).text_color(look(cx).quiet);
        let words = div()
            .flex_1()
            .min_w_0()
            .line_height(px(20.))
            .child(self.words)
            .children(
                self.which
                    .map(|which| ui::quiet(which, cx).text_size(px(12.))),
            );
        div()
            .flex()
            .gap(px(10.))
            .child(icon.mt(px(2.)))
            .child(words)
            .children(is_new.then(|| ui::tag("New", false, cx)))
    }
}

type Marked = Vec<(Says, bool)>;

fn marked<T: PartialEq>(all: &[T], had: Option<&[T]>, says: impl Fn(&T) -> Says) -> Marked {
    let is_new = |it: &T| had.is_some_and(|had| !had.contains(it));
    all.iter().map(|it| (says(it), is_new(it))).collect()
}

fn group(title: &'static str, all: &Marked, cx: &App) -> Div {
    let rows = all.iter().cloned();
    let rows = rows.map(|(says, is_new)| says.render(is_new, cx));
    let none = all
        .is_empty()
        .then(|| ui::quiet("None", cx).line_height(px(20.)));
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(ui::quiet(title, cx).text_size(px(12.)))
        .children(rows)
        .children(none)
}

pub struct Permissions {
    of: Option<String>,
    brings: Marked,
    may: Marked,
}

impl Permissions {
    pub fn of(state: &State, it: impl Into<Wants>) -> Self {
        Self::beside(state, &it.into(), None)
    }

    pub fn since(state: &State, it: impl Into<Wants>, had: impl Into<Wants>) -> Self {
        Self::beside(state, &it.into(), Some(&had.into()))
    }

    fn beside(state: &State, it: &Wants, had: Option<&Wants>) -> Self {
        Self {
            of: None,
            brings: marked(&it.brings, had.map(|had| &*had.brings), |it| it.says(state)),
            may: marked(
                &Permission::all(it),
                had.map(Permission::all).as_deref(),
                |it| it.says(state),
            ),
        }
    }

    pub fn named(self, name: String) -> Self {
        Self {
            of: Some(name),
            ..self
        }
    }

    pub fn side_by_side(&self, cx: &App) -> Div {
        let column = |all: Div| all.flex_1().min_w(COLUMN);
        let brings = (!self.brings.is_empty()).then(|| group("You get", &self.brings, cx));
        panel(cx)
            .items_start()
            .gap(px(24.))
            .py(px(16.))
            .rounded(CORNER)
            .children(brings.map(column))
            .child(column(group("Permissions", &self.may, cx)))
    }

    pub fn render(&self, cx: &App) -> AnyElement {
        let name = self.of.clone();
        let name = name.map(|name| div().font_weight(FontWeight::SEMIBOLD).child(name));
        let brings = (!self.brings.is_empty()).then(|| group("You get", &self.brings, cx));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(18.))
            .py(px(6.))
            .children(name)
            .children(brings)
            .child(group("Permissions", &self.may, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logos::Assets;
    use meh_proto::extension::{Brings, Tools};
    use serde_json::json;
    use std::{collections::BTreeMap, fmt, prelude::v1::test};

    impl fmt::Display for Says {
        fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
            match &self.which {
                Some(which) => write!(f, "{}: {which}", self.words),
                None => f.write_str(&self.words),
            }
        }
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
            its.says(&State::default()).to_string()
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
        let is_new = |now| Permissions::since(&State::default(), now, had.clone()).may[0].1;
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
        all.map(|it| it.says(&State::default()).to_string())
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
        let may = Permissions::since(&State::default(), wants(true), wants(false)).may;
        assert_eq!(
            may.iter().map(|its| its.1).collect::<Vec<_>>(),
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
        let new = |now| Permissions::since(&State::default(), now, had.clone()).may[1].1;
        assert!(!new(had.clone()) && new(wants(command("1.2.4"))));
    }

    #[test]
    fn everything_one_can_do_has_a_row_and_what_you_get_isnt_among_them() {
        assert!(said(&Scopes::default(), None).is_empty());
        let scopes = Scopes {
            read: Reads::All(true),
            changes: true,
            threads: true,
            say: true,
        };
        assert_eq!(
            said(&scopes, runs("node server.mjs")),
            [
                "Run a program on your devices",
                "Read any file in a thread's worktree",
                "See what a thread changed",
                "See the threads in a project",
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
        let all = Permissions::of(
            &State::default(),
            Wants {
                agent: None,
                sells: None,
                brings: Gain::all(brings, None),
                scopes,
                runs: runs("node server.mjs"),
                account: Some(acme(&["mcp.acme.dev", "eu.acme.dev"])),
                commands: command("1.2.3"),
                sends_threads: true,
                settings_writes: true,
            },
        );
        for (it, is_new) in all.brings.iter().chain(&all.may) {
            let path = format!("icons/{}.svg", it.icon);
            assert!(matches!(Assets.load(&path), Ok(Some(_))), "{path}");
            assert!(!is_new);
        }
    }

    #[test]
    fn an_agent_without_a_plan_of_its_own_lists_none() {
        let rows = |of: Harness, uses_keys| {
            let agent = Works {
                agent: of,
                ways: State::default().ways(of),
                uses_keys,
            };
            let its = Permissions::of(
                &State::default(),
                Wants {
                    brings: Gain::plan_of(&agent).into_iter().collect(),
                    agent: Some(agent),
                    sells: None,
                    scopes: Scopes::default(),
                    runs: None,
                    account: None,
                    commands: Commands::new(),
                    sends_threads: false,
                    settings_writes: false,
                },
            );
            let all = its.brings.iter().chain(&its.may);
            all.map(|(it, _)| it.words.to_string()).collect::<Vec<_>>()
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
    fn an_offered_agent_or_provider_says_the_same_as_once_you_have_it() {
        let read = |name: &str| {
            let manifest: Value = serde_json::from_str(meh_bundle::manifest(name)).unwrap();
            let its = &manifest["extensions"]["tools.meh"];
            let offer = OfferedExtension {
                extension: name.to_owned(),
                name: its["name"].as_str().unwrap().to_owned(),
                agent: its["agent"].clone(),
                provider: its["provider"].clone(),
                ..OfferedExtension::default()
            };
            Permissions::of(&State::default(), Wants::of_an_offer(&offer).unwrap())
        };
        let rows = |all: &Marked| {
            let all = all.iter().map(|(it, _)| it.words.to_string());
            all.collect::<Vec<_>>()
        };
        let codex = read("codex");
        assert_eq!(rows(&codex.brings), ["Your ChatGPT plan"]);
        let program = "Run a program on your devices";
        let keys = "Use the keys you choose for it";
        assert_eq!(rows(&codex.may), [program, "Sign in to chatgpt.com", keys]);
        let radius = "Send your Radius key to radius.pi.dev";
        assert_eq!(rows(&read("pi").may), [program, keys, radius]);
        let sends = "Send your OpenRouter key to openrouter.ai";
        assert_eq!(rows(&read("openrouter").may), [sends]);

        let later = OfferedExtension {
            extension: "codex".to_owned(),
            agent: json!({"thinks": true}),
            ..OfferedExtension::default()
        };
        assert_eq!(Wants::of_an_offer(&later), None);
    }

    #[test]
    fn what_runs_on_the_device_says_that_apps_on_it_arent_sandboxed() {
        let offer = |on_device| OfferedExtension {
            runs: Some("node server.mjs".to_owned()),
            on_device,
            ..OfferedExtension::default()
        };
        let wants = |offer| Wants::of_an_offer(&offer).unwrap();
        assert!(wants(offer(true)).is_only_a_program());
        let and_says = OfferedExtension {
            scopes: json!({"say": true}),
            ..offer(true)
        };
        assert!(!wants(and_says).is_only_a_program());
        assert!(!wants(OfferedExtension::default()).is_only_a_program());
        let says = |on_device| all_of(&wants(offer(on_device)));
        let row = "Run a program on your devices";
        assert_eq!(says(false), [row]);
        let also = "Apps your agents run on it aren't sandboxed";
        assert_eq!(says(true), [format!("{row}: {also}")]);
    }

    #[test]
    fn a_program_of_one_from_an_older_gateway_is_listed_though_nobody_says_which() {
        let mut kept = json!(Kept::without_files(&meh_bundle::package("browser")));
        let had = kept.as_object_mut().unwrap().remove("program");
        assert!(had.is_some());
        let kept: Kept = serde_json::from_value(kept).unwrap();
        let wants = Wants::of_kept("browser", &kept).unwrap();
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
            let Permissions { brings, may, .. } =
                Permissions::since(&State::default(), now, had.clone());
            let all = brings.into_iter().chain(may).filter(|(_, is_new)| *is_new);
            all.map(|(it, _)| it.words.to_string()).collect::<Vec<_>>()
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
