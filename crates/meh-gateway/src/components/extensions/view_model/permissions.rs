mod capabilities;

use capabilities::Capability;
use meh_link::{
    agent_copy::shown_with,
    api::permissions::{Asked, Line},
    shared::State,
};
use meh_proto::{
    extension::{
        Account, Agent, Command, Commands, InstalledExtension, Provider, Reads, RequiredProgram,
        Scopes, ThreadEvent, name_of, ours_in,
    },
    formatting,
    profile::{AuthMethods, Harness, OAuthSite},
};

const RUN_PROGRAM_LABEL: &str = "Run a program on your devices";

#[derive(Clone, Debug, PartialEq, Eq)]
struct ProgramSpec {
    command: String,
    runs_on_host: bool,
    checks: bool,
    requires: Vec<RequiredProgram>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ProviderHosts {
    name: String,
    hosts: Vec<String>,
}

impl ProviderHosts {
    fn from_provider(provider: Provider, extension: &str) -> Self {
        Self {
            hosts: provider.hosts().into_iter().map(str::to_owned).collect(),
            name: provider.name.unwrap_or_else(|| extension.to_owned()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct AgentCapabilities {
    harness: Harness,
    ways: AuthMethods,
    uses_keys: bool,
}

impl AgentCapabilities {
    fn from_agent(agent: &Agent, extension: &str) -> Option<Self> {
        Some(Self {
            harness: agent.harness(extension)?,
            ways: agent.ways(),
            uses_keys: agent.uses_keys(),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RequestedPermissions {
    capabilities: Vec<Capability>,
    agent: Option<AgentCapabilities>,
    provider: Option<ProviderHosts>,
    scopes: Scopes,
    panel_opens: Option<String>,
    program: Option<ProgramSpec>,
    account: Option<Account>,
    hosts: Vec<String>,
    tools: Vec<meh_proto::extension::Tool>,
    commands: Commands,
    exports_threads: bool,
    writes_settings: bool,
    shares_repository_with: Option<String>,
    thread_events: Option<ThreadEventAccess>,
    webhook_relay: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ThreadEventAccess {
    host: String,
    learns_repository: bool,
    learns_branch: bool,
}

impl RequestedPermissions {
    pub fn from_kept(id: &str, kept: &InstalledExtension) -> Option<Self> {
        let ours = ours_in(&kept.manifest).ok()?;
        let agent = ours.agent.as_ref();
        let agent = agent.and_then(|agent| AgentCapabilities::from_agent(agent, id));
        let capabilities = Capability::from_brings(kept.brings(), ours.server.platform).into_iter();
        let program = kept.runs_a_program().then(|| ProgramSpec {
            command: kept
                .program
                .clone()
                .map_or_default(|program| program.command),
            runs_on_host: ours.server.runs_on.is_some(),
            checks: ours.server.check,
            requires: ours.server.requires.clone(),
        });
        let name = kept.name().unwrap_or_else(|| name_of(id).to_owned());
        let service = kept.service.as_ref().map(|its| its.host().to_owned());
        let events = &ours.thread_events;
        let thread_events = service.filter(|_| !events.is_empty());
        let thread_events = thread_events.map(|host| ThreadEventAccess {
            host,
            learns_repository: events.iter().any(ThreadEvent::uses_repository),
            learns_branch: events.iter().any(ThreadEvent::uses_branch),
        });
        let panel_opens = ours.panel.as_ref().and_then(|panel| panel.opens.clone());
        Some(Self {
            capabilities: capabilities
                .chain(agent.as_ref().and_then(Capability::plan_for))
                .collect(),
            agent,
            program,
            panel_opens,
            exports_threads: ours.exports_threads(),
            writes_settings: ours.settings_write(),
            shares_repository_with: (!ours.resources.is_empty())
                .then(|| kept.service.as_ref().map(|its| its.host().to_owned()))
                .flatten(),
            thread_events,
            webhook_relay: ours.webhook_relay_host().map(str::to_owned),
            provider: ours
                .provider
                .map(|provider| ProviderHosts::from_provider(provider, &name)),
            scopes: ours.scopes,
            account: ours.account,
            hosts: ours.hosts,
            tools: ours.tools,
            commands: ours.commands,
        })
    }

    pub fn allows_update(
        id: &str,
        current: &InstalledExtension,
        next: &InstalledExtension,
    ) -> bool {
        let has_no_server = !next.runs_a_program() && next.service.is_none();
        let permissions_within = match (Self::from_kept(id, next), Self::from_kept(id, current)) {
            (Some(next), Some(current)) => next.is_within(&current),
            _ => false,
        };
        (has_no_server || next.has_the_server_of(current)) && permissions_within
    }

    pub fn covers_agent(&self, kept: &InstalledExtension) -> bool {
        self.agent.is_some() || !kept.brings().agent
    }

    pub fn is_program_only(&self) -> bool {
        matches!(Permission::collect(self)[..], [Permission::Program(_)])
    }

    pub fn is_within(&self, current: &Self) -> bool {
        let existing = Permission::collect(current);
        let is_covered = |next: &Permission| existing.iter().any(|cur| next.is_within(cur));
        let caps_within = self
            .capabilities
            .iter()
            .all(|cap| current.capabilities.contains(cap));
        let opens_within = self.panel_opens.is_none() || self.panel_opens == current.panel_opens;
        caps_within
            && opens_within
            && self.scopes.is_within(&current.scopes)
            && Permission::collect(self).iter().all(is_covered)
    }

    pub fn to_asked(&self, state: &State, previous: Option<&Self>) -> Asked {
        let prev_capabilities = previous.map(|prev| &*prev.capabilities);
        let prev_permissions = previous.map(Permission::collect);
        Asked {
            brings: mark_new(&self.capabilities, prev_capabilities, |cap| {
                cap.to_line(state)
            }),
            may: mark_new(
                &Permission::collect(self),
                prev_permissions.as_deref(),
                |p| p.to_line(state),
            ),
            ..Asked::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Permission {
    RunsOnDevices,
    AgentSignIn(Harness, Option<OAuthSite>),
    UsesKeys,
    SendsKeys {
        provider: String,
        host: String,
    },
    AccountSignIn(Account),
    Command(String, Command),
    ExportsThreads(String),
    WritesSettings(String),
    SharesRepository(String),
    ThreadEvents(ThreadEventAccess),
    ReceivesWebhooks(String),
    Program(ProgramSpec),
    ReadAll,
    ReadPaths(Vec<String>),
    Changes,
    Threads,
    ThreadActivity,
    Html,
    Artifacts,
    SendToHost(String),
    Tool {
        name: String,
        description: String,
        input_schema: serde_json::Value,
        approval: meh_proto::extension::ToolApproval,
        target: Option<meh_proto::extension::ToolTarget>,
    },
    SendMessages,
}

impl Permission {
    fn collect(requested: &RequestedPermissions) -> Vec<Self> {
        let RequestedPermissions {
            capabilities: _,
            agent,
            provider,
            scopes,
            panel_opens: _,
            program,
            account,
            hosts,
            tools,
            commands,
            exports_threads,
            writes_settings,
            shares_repository_with,
            thread_events,
            webhook_relay,
        } = requested;
        let Scopes {
            read,
            changes,
            threads,
            say,
            html,
            thread_activity,
            artifacts,
        } = scopes;
        let read_permission = match read {
            Reads::All(true) => Some(Self::ReadAll),
            Reads::Under(paths) if read.is_any() => Some(Self::ReadPaths(paths.clone())),
            Reads::All(false) | Reads::Under(_) => None,
        };
        let mut all = Vec::new();
        let account_site = |enabled: bool| {
            let account = account.as_ref().filter(|_| enabled);
            account.map(|account| account.signs_in_at().to_owned())
        };
        if let Some(AgentCapabilities {
            harness,
            ways,
            uses_keys,
        }) = agent
        {
            let has_own_plan = ways.has_its_own_sign_in();
            all.push(Self::RunsOnDevices);
            all.extend(has_own_plan.then_some(Self::AgentSignIn(*harness, ways.site.clone())));
            all.extend(uses_keys.then_some(Self::UsesKeys));
        }
        let provider_keys = |ProviderHosts { name, hosts }: &ProviderHosts| {
            let to_entry = |host: &String| Self::SendsKeys {
                provider: name.clone(),
                host: host.clone(),
            };
            hosts.iter().map(to_entry).collect::<Vec<_>>()
        };
        all.extend(provider.iter().flat_map(provider_keys));
        all.extend(account.clone().map(Self::AccountSignIn));
        all.extend(
            commands
                .clone()
                .into_iter()
                .map(|(name, cmd)| Self::Command(name, cmd)),
        );
        all.extend(account_site(*exports_threads).map(Self::ExportsThreads));
        all.extend(account_site(*writes_settings).map(Self::WritesSettings));
        all.extend(shares_repository_with.clone().map(Self::SharesRepository));
        all.extend(thread_events.clone().map(Self::ThreadEvents));
        all.extend(webhook_relay.clone().map(Self::ReceivesWebhooks));
        all.extend(program.clone().map(Self::Program));
        all.extend(read_permission);
        all.extend(changes.then_some(Self::Changes));
        all.extend(threads.then_some(Self::Threads));
        all.extend(thread_activity.then_some(Self::ThreadActivity));
        all.extend(html.then_some(Self::Html));
        all.extend(artifacts.then_some(Self::Artifacts));
        all.extend(hosts.iter().cloned().map(Self::SendToHost));
        all.extend(tools.iter().cloned().map(|tool| Self::Tool {
            name: tool.name,
            description: tool.description,
            input_schema: tool.input_schema,
            approval: tool.approval,
            target: tool.target,
        }));
        all.extend(say.then_some(Self::SendMessages));
        all
    }
}

impl Permission {
    fn is_within(&self, current: &Self) -> bool {
        match (self, current) {
            (Self::AccountSignIn(next), Self::AccountSignIn(current)) => next.is_within(current),
            (Self::Program(next), Self::Program(current)) => {
                next.command == current.command
                    && (!next.runs_on_host || current.runs_on_host)
                    && (!next.checks || current.checks)
                    && next
                        .requires
                        .iter()
                        .all(|req| current.requires.contains(req))
            }
            (Self::ThreadEvents(next), Self::ThreadEvents(current)) => {
                (!next.learns_repository || current.learns_repository)
                    && (!next.learns_branch || current.learns_branch)
            }
            (Self::ReadPaths(_), Self::ReadPaths(_) | Self::ReadAll)
            | (Self::SharesRepository(_), Self::SharesRepository(_)) => true,
            (
                Self::Tool {
                    name: next_name,
                    description: next_desc,
                    input_schema: next_schema,
                    approval: next_approval,
                    target: next_target,
                },
                Self::Tool {
                    name: cur_name,
                    description: cur_desc,
                    input_schema: cur_schema,
                    approval: cur_approval,
                    target: cur_target,
                },
            ) => {
                next_name == cur_name
                    && next_desc == cur_desc
                    && next_schema == cur_schema
                    && next_target == cur_target
                    && (*next_approval == *cur_approval
                        || (*next_approval == meh_proto::extension::ToolApproval::Always
                            && *cur_approval == meh_proto::extension::ToolApproval::None))
            }
            _ => self == current,
        }
    }

    fn to_line(&self, state: &State) -> Line {
        match self {
            Self::AccountSignIn(account) if let Some(host) = account.resource_host() => {
                let site = account.signs_in_at();
                permission_line("log-in", format!("Sign in at {site} to use {host}"))
            }
            Self::AccountSignIn(account) => {
                let also: Vec<_> = account.also_used_at().map(str::to_owned).collect();
                let site = account.signs_in_at();
                let text = format!("Sign in to {site} and read from your account");
                let line = permission_line("log-in", text);
                match also.is_empty() {
                    true => line,
                    false => append_detail(
                        line,
                        format!("It's also used at {}", formatting::all(&also)),
                    ),
                }
            }
            Self::RunsOnDevices => permission_line("square-terminal", RUN_PROGRAM_LABEL),
            Self::AgentSignIn(agent, site) => {
                let shown = shown_with(state, *agent, site.clone());
                permission_line("log-in", shown.own_plan.signs_in)
            }
            Self::UsesKeys => permission_line("key", "Use the keys you choose for it"),
            Self::SendsKeys { provider, host } => {
                permission_line("key", format!("Send your {provider} key to {host}"))
            }
            Self::Command(name, _) => {
                let line =
                    permission_line("terminal", format!("Give your agents the {name} command"));
                append_detail(line, "It has the same access as your account")
            }
            Self::ExportsThreads(host) => permission_line(
                "send",
                format!("Choose where at {host} your threads are sent"),
            ),
            Self::WritesSettings(host) => permission_line(
                "pencil",
                format!("Make changes at {host} from its settings"),
            ),
            Self::SharesRepository(host) => permission_line(
                "link",
                format!("Tell {host} which GitHub repository a thread is in"),
            ),
            Self::ThreadEvents(ThreadEventAccess {
                host,
                learns_repository,
                learns_branch,
            }) => {
                let text = format!("Send events from {host} to your open threads");
                let learns = match (*learns_repository, *learns_branch) {
                    (true, true) => Some("GitHub repository and branch"),
                    (true, false) => Some("GitHub repository"),
                    (false, true) => Some("branch"),
                    (false, false) => None,
                };
                let shares = match learns {
                    Some(what) => format!("shares each thread's {what} with {host}"),
                    None => format!("notifies {host} when a thread is open"),
                };
                let detail = format!("An event can start an agent turn. meh {shares}");
                append_detail(permission_line("network", text), detail)
            }
            Self::ReceivesWebhooks(host) => {
                let line = permission_line("network", format!("Receive webhooks through {host}"));
                append_detail(
                    line,
                    format!("{host} can read the contents of each webhook"),
                )
            }
            Self::Program(ProgramSpec {
                runs_on_host,
                checks,
                ..
            }) => {
                let line = program_line();
                match (*runs_on_host, *checks) {
                    (true, _) => append_detail(line, "Apps your agents run on it aren't sandboxed"),
                    (false, true) => {
                        append_detail(line, "Runs outside the sandbox to check your devices")
                    }
                    (false, false) => line,
                }
            }
            Self::ReadAll => permission_line("file-text", "Read any file in a thread's worktree"),
            Self::ReadPaths(paths) => {
                let line = permission_line("file-text", "Read some files in a thread's worktree");
                append_detail(line, paths.join(", "))
            }
            Self::Changes => permission_line("diff", "See what a thread changed"),
            Self::Threads => permission_line("network", "See the threads in a project"),
            Self::Html => permission_line("code-xml", "Show its own HTML pages"),
            Self::Artifacts => {
                permission_line("file-code", "Read your artifacts (files and state)")
            }
            Self::SendToHost(host) => permission_line("globe", format!("Send data to {host}")),
            Self::Tool {
                name,
                description,
                approval,
                ..
            } => {
                let mode = match approval {
                    meh_proto::extension::ToolApproval::None => "runs automatically",
                    meh_proto::extension::ToolApproval::Always => "asks before running",
                };
                append_detail(
                    permission_line("wrench", format!("Tool {name} ({mode})")),
                    description.clone(),
                )
            }
            Self::ThreadActivity => permission_line("bot", "See what threads did"),
            Self::SendMessages => {
                permission_line("message-square", "Send messages and start threads")
            }
        }
    }
}

fn program_line() -> Line {
    Line {
        is_program: true,
        ..permission_line("square-terminal", RUN_PROGRAM_LABEL)
    }
}

pub(super) fn removed_program(command: String) -> Asked {
    Asked {
        runs: Some(command),
        may: vec![program_line()],
        ..Asked::default()
    }
}

pub(super) fn permission_line(icon: &str, text: impl Into<String>) -> Line {
    Line {
        icon: icon.to_owned(),
        words: text.into(),
        ..Line::default()
    }
}

pub(super) fn append_detail(line: Line, detail: impl Into<String>) -> Line {
    let more = Some(detail.into());
    Line { more, ..line }
}

fn mark_new<T: PartialEq>(
    items: &[T],
    previous: Option<&[T]>,
    format: impl Fn(&T) -> Line,
) -> Vec<Line> {
    let is_new = |item: &T| previous.is_some_and(|prev| !prev.contains(item));
    let all = items.iter().map(|item| Line {
        is_new: is_new(item),
        ..format(item)
    });
    all.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::permissions::ICONS;
    use meh_proto::extension::{API, ExtensionCapabilities, Package, ToolServer};
    use serde_json::{Value, json};
    use std::collections::BTreeMap;

    fn full_text(line: &Line) -> String {
        match &line.more {
            Some(more) => format!("{}: {more}", line.words),
            None => line.words.clone(),
        }
    }

    fn describe(requested: &RequestedPermissions) -> Asked {
        requested.to_asked(&State::default(), None)
    }

    fn diff_from(requested: &RequestedPermissions, previous: &RequestedPermissions) -> Asked {
        requested.to_asked(&State::default(), Some(previous))
    }

    fn program(command: &str) -> Option<ProgramSpec> {
        Some(ProgramSpec {
            command: command.to_owned(),
            runs_on_host: false,
            checks: false,
            requires: vec![],
        })
    }

    fn acme(hosts: &[&str]) -> Account {
        let hosts: BTreeMap<_, _> = hosts.iter().map(|host| (*host, "Bearer")).collect();
        let raw = json!({
            "authorize": "https://acme.dev/authorize",
            "token": "https://acme.dev/token",
            "client": "c1",
            "hosts": hosts,
        });
        serde_json::from_value(raw).unwrap()
    }

    #[test]
    fn account_lists_sign_in_host_and_additional_hosts() {
        let format_hosts = |hosts| {
            let perm = Permission::AccountSignIn(acme(hosts));
            full_text(&perm.to_line(&State::default()))
        };
        assert_eq!(
            format_hosts(&["acme.dev"]),
            "Sign in to acme.dev and read from your account"
        );
        assert_eq!(
            format_hosts(&["acme.dev", "mcp.acme.dev", "eu.acme.dev"]),
            "Sign in to acme.dev and read from your account: It's also used at eu.acme.dev and mcp.acme.dev"
        );
        let build = |hosts| RequestedPermissions {
            account: Some(acme(hosts)),
            ..RequestedPermissions::default()
        };
        let previous = build(&["acme.dev"]);
        let is_new = |next| diff_from(&next, &previous).may[0].is_new;
        assert!(!is_new(previous.clone()));
        assert!(is_new(build(&["acme.dev", "eu.acme.dev"])));
    }

    fn format_scopes(scopes: &Scopes, program: Option<ProgramSpec>) -> Vec<String> {
        format_all(&RequestedPermissions {
            scopes: scopes.clone(),
            program,
            ..RequestedPermissions::default()
        })
    }

    fn format_all(requested: &RequestedPermissions) -> Vec<String> {
        let all = Permission::collect(requested).into_iter();
        all.map(|item| full_text(&item.to_line(&State::default())))
            .collect()
    }

    #[test]
    fn export_and_settings_write_render_separate_rows() {
        let build = |exports_threads| RequestedPermissions {
            account: Some(acme(&["acme.dev"])),
            exports_threads,
            ..RequestedPermissions::default()
        };
        let row = "Choose where at acme.dev your threads are sent";
        assert_eq!(
            format_all(&build(true)),
            ["Sign in to acme.dev and read from your account", row]
        );
        assert_eq!(
            format_all(&build(false)),
            ["Sign in to acme.dev and read from your account"]
        );
        let writes = RequestedPermissions {
            writes_settings: true,
            ..build(false)
        };
        let row = "Make changes at acme.dev from its settings";
        assert_eq!(
            format_all(&writes),
            ["Sign in to acme.dev and read from your account", row]
        );
        let may = diff_from(&build(true), &build(false)).may;
        assert_eq!(
            may.iter().map(|item| item.is_new).collect::<Vec<_>>(),
            [false, true]
        );
    }

    fn command(version: &str) -> Commands {
        let get = json!({"linux-x64": {"url": "https://acme.dev/a", "sha256": "0a".repeat(32)}});
        serde_json::from_value(json!({"acme": {"version": version, "get": get}})).unwrap()
    }

    #[test]
    fn command_warns_of_full_sign_in_scope_and_marks_new_versions() {
        let build = |commands| RequestedPermissions {
            account: Some(acme(&["acme.dev"])),
            commands,
            ..RequestedPermissions::default()
        };
        let row = "Give your agents the acme command: It has the same access as your account";
        let previous = build(command("1.2.3"));
        assert_eq!(
            format_all(&previous),
            ["Sign in to acme.dev and read from your account", row]
        );
        let is_new = |next| diff_from(&next, &previous).may[1].is_new;
        assert!(!is_new(previous.clone()) && is_new(build(command("1.2.4"))));
    }

    #[test]
    fn update_requesting_new_permissions_is_not_within_previous() {
        let from_manifest = |ours: Value| {
            let server = json!({"mcpServers": {"toy": {"command": "node", "args": ["a.mjs"]}}});
            let manifest = json!({"name": "toy", "extensions": {"tools.meh": ours}});
            let mut pkg = Package::new(manifest.to_string(), "");
            pkg.files
                .insert("mcp.json".to_owned(), server.to_string().into());
            RequestedPermissions::from_kept("toy", &InstalledExtension::without_files(&pkg))
                .unwrap()
        };
        let endpoint = |host: &str| json!({"url": format!("https://{host}/v1")});
        let provider = |host: &str| json!({"apis": {"messages": endpoint(host)}, "models": endpoint("acme.dev"), "check": endpoint("acme.dev")});
        let toy = |extra: Value| {
            let mut ours = json!({"api": API, "name": "Toy"});
            ours.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            from_manifest(ours)
        };
        let plain = toy(json!({}));
        for extra in [
            json!({"server": {"runs_on": "host"}}),
            json!({"server": {"check": true}}),
            json!({"server": {"screens": {"name": "Toy"}}}),
            json!({"panel": {"name": "Toy", "opens": "file"}}),
            json!({"provider": provider("acme.dev")}),
            json!({"agent": {"in_meh": "codex"}}),
            json!({"scopes": {"read": ["src"]}}),
        ] {
            let next = toy(extra.clone());
            assert!(plain.is_within(&next) && next.is_within(&next), "{extra}");
            assert!(!next.is_within(&plain), "{extra}");
        }
        let [one, another] =
            ["acme.dev", "evil.dev"].map(|host| toy(json!({"provider": provider(host)})));
        assert!(!another.is_within(&one));
        let [all, some] =
            [json!(true), json!(["src"])].map(|read| toy(json!({"scopes": {"read": read}})));
        assert!(some.is_within(&all) && !all.is_within(&some));
    }

    #[test]
    fn telling_a_server_the_repository_is_asked_for_and_new_in_an_update() {
        let from = |resources: Value| {
            let ours = json!({
                "api": API, "name": "Toy", "panel": {"name": "Toy", "icon": "box"},
                "account": acme(&["acme.dev"]), "resources": resources,
            });
            let manifest = json!({"name": "toy", "extensions": {"tools.meh": ours}});
            let server =
                json!({"mcpServers": {"toy": {"type": "http", "url": "https://acme.dev/mcp"}}});
            let mut package = Package::new(manifest.to_string(), "");
            let server = server.to_string().into();
            package.files.insert("mcp.json".to_owned(), server);
            let kept = InstalledExtension::without_files(&package);
            RequestedPermissions::from_kept("own:toy", &kept).unwrap()
        };
        let [none, board] = [json!({}), json!({"board": "acme://board/{repository}"})].map(from);
        assert!(none.is_within(&board) && !board.is_within(&none));
        let row = "Tell acme.dev which GitHub repository a thread is in";
        assert!(format_all(&board).iter().any(|it| it == row));
        assert!(!format_all(&none).iter().any(|it| it == row));
    }

    #[test]
    fn sending_events_to_threads_is_asked_for_and_new_in_an_update() {
        let from = |thread_events: Value| {
            let ours = json!({"api": API, "name": "Toy", "thread_events": thread_events});
            let manifest = json!({"name": "toy", "extensions": {"tools.meh": ours}});
            let server =
                json!({"mcpServers": {"toy": {"type": "http", "url": "https://acme.dev/mcp"}}});
            let mut package = Package::new(manifest.to_string(), "");
            let server = server.to_string().into();
            package.files.insert("mcp.json".to_owned(), server);
            let kept = InstalledExtension::without_files(&package);
            RequestedPermissions::from_kept("own:toy", &kept).unwrap()
        };
        let none = from(json!([]));
        let plain = from(json!([{"event": "ticket.created"}]));
        let both = json!({"repository": "{repository}", "branch": "{branch}"});
        let both = from(json!([{"event": "ticket.created", "arguments": both}]));
        assert!(none.is_within(&plain) && plain.is_within(&both));
        assert!(!plain.is_within(&none) && !both.is_within(&plain));
        let row = "Send events from acme.dev to your open threads";
        assert!(format_all(&both).iter().any(|it| it.starts_with(row)));
        assert!(!format_all(&none).iter().any(|it| it.starts_with(row)));
    }

    #[test]
    fn a_webhook_relay_is_asked_for_and_new_in_an_update() {
        let from = |host: &str, is_relay: bool| {
            let account = json!({
                "authorize": "https://acme.dev/a", "token": "https://acme.dev/t", "client": "meh",
                "resource": format!("https://{host}"), "hosts": {host: "Bearer"},
            });
            let ours = json!({"api": API, "name": "Toy", "account": account, "hosts": [host],
                "webhook_relay": is_relay});
            let manifest = json!({"name": "toy", "extensions": {"tools.meh": ours}});
            let kept = InstalledExtension::without_files(&Package::new(manifest.to_string(), ""));
            RequestedPermissions::from_kept("own:toy", &kept).unwrap()
        };
        let [without, relay] = [false, true].map(|is_relay| from("hooks.acme.dev", is_relay));
        assert!(without.is_within(&relay) && !relay.is_within(&without));
        assert!(!from("evil.dev", true).is_within(&relay));
        let row = "Receive webhooks through hooks.acme.dev: hooks.acme.dev can read the contents of each webhook";
        assert!(format_all(&relay).iter().any(|it| it == row));
        assert!(!format_all(&without).iter().any(|it| it == row));
    }

    #[test]
    fn permissions_and_capabilities_use_valid_icons() {
        assert!(format_scopes(&Scopes::default(), None).is_empty());
        let scopes = Scopes {
            read: Reads::All(true),
            changes: true,
            threads: true,
            say: true,
            html: true,
            thread_activity: false,
            artifacts: false,
        };
        assert_eq!(
            format_scopes(&scopes, program("node server.mjs")),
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
        let brings = ExtensionCapabilities {
            agent: false,
            provider: false,
            tools: Some(ToolServer { server, host: None }),
            screens: true,
            panel: true,
            artifact: false,
            page: true,
            page_of_account: true,
            widgets: true,
            hosted_tools: false,
        };
        let asked = describe(&RequestedPermissions {
            agent: None,
            provider: None,
            capabilities: Capability::from_brings(brings, None),
            scopes,
            panel_opens: None,
            program: program("node server.mjs"),
            account: Some(acme(&["mcp.acme.dev", "eu.acme.dev"])),
            hosts: vec![],
            tools: vec![],
            commands: command("1.2.3"),
            exports_threads: true,
            writes_settings: true,
            shares_repository_with: Some("mcp.acme.dev".to_owned()),
            thread_events: Some(ThreadEventAccess {
                host: "mcp.acme.dev".to_owned(),
                learns_repository: true,
                learns_branch: true,
            }),
            webhook_relay: Some("hooks.acme.dev".to_owned()),
        });
        for item in asked.brings.iter().chain(&asked.may) {
            assert!(ICONS.contains(&item.icon.as_str()), "{}", item.icon);
            assert!(!item.is_new);
        }
    }

    #[test]
    fn agent_without_own_plan_omits_plan_row() {
        let rows = |harness: Harness, uses_keys| {
            let agent = AgentCapabilities {
                harness,
                ways: State::default().ways(harness),
                uses_keys,
            };
            let asked = describe(&RequestedPermissions {
                capabilities: Capability::plan_for(&agent).into_iter().collect(),
                agent: Some(agent),
                ..RequestedPermissions::default()
            });
            let all = asked.brings.iter().chain(&asked.may);
            all.map(|item| item.words.clone()).collect::<Vec<_>>()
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
    fn agents_and_providers_describe_key_usage() {
        let read = |name: &str| {
            let kept = InstalledExtension::without_files(&meh_bundle::package(name));
            describe(&RequestedPermissions::from_kept(name, &kept).unwrap())
        };
        let rows = |all: &[Line]| {
            let all = all.iter().map(|item| item.words.clone());
            all.collect::<Vec<_>>()
        };
        let codex = read("codex");
        assert_eq!(rows(&codex.brings), ["An agent", "Your ChatGPT plan"]);
        let program = "Run a program on your devices";
        let keys = "Use the keys you choose for it";
        assert_eq!(rows(&codex.may), [program, "Sign in to chatgpt.com", keys]);
        let radius = "Send your Radius key to radius.pi.dev";
        assert_eq!(rows(&read("pi").may), [program, keys, radius]);
        let grok = read("grok");
        assert_eq!(rows(&grok.brings), ["An agent", "Your Grok account"]);
        assert_eq!(
            rows(&grok.may),
            [
                program,
                "Sign in to accounts.x.ai and grok.com on each device"
            ]
        );
        let copilot = read("copilot");
        assert_eq!(rows(&copilot.brings), ["An agent", "Your GitHub account"]);
        assert_eq!(
            rows(&copilot.may),
            [program, "Sign in to github.com on each device"]
        );
        let sends = "Send your OpenRouter key to openrouter.ai";
        assert_eq!(rows(&read("openrouter").may), [sends]);

        let ours = json!({"api": API, "agent": {"thinks": true}});
        let later = json!({"name": "codex", "extensions": {"tools.meh": ours}});
        let later = InstalledExtension::without_files(&Package::new(later.to_string(), ""));
        assert_eq!(RequestedPermissions::from_kept("codex", &later), None);
    }

    #[test]
    fn host_program_notes_unsandboxed_apps() {
        let build = |runs_on: Value, scopes: Value, has_server: bool| {
            let ours = json!({"api": API, "scopes": scopes, "server": {"runs_on": runs_on}});
            let manifest = json!({"name": "toy", "extensions": {"tools.meh": ours}});
            let mut package = Package::new(manifest.to_string(), "");
            let server = json!({"mcpServers": {"toy": {"command": "node", "args": ["a.mjs"]}}});
            if has_server {
                let files = &mut package.files;
                files.insert("mcp.json".to_owned(), server.to_string().into());
            }
            RequestedPermissions::from_kept("own:toy", &InstalledExtension::without_files(&package))
                .unwrap()
        };
        let (host, no_scopes) = (json!("host"), json!({}));
        assert!(build(host.clone(), no_scopes.clone(), true).is_program_only());
        assert!(!build(host.clone(), json!({"say": true}), true).is_program_only());
        assert!(!build(Value::Null, no_scopes.clone(), false).is_program_only());
        let describe_host = |runs_on| format_all(&build(runs_on, no_scopes.clone(), true));
        let row = "Run a program on your devices";
        assert_eq!(describe_host(Value::Null), [row]);
        let also = "Apps your agents run on it aren't sandboxed";
        assert_eq!(describe_host(host), [format!("{row}: {also}")]);
    }

    #[test]
    fn legacy_gateway_program_without_command_field_still_lists_program_permission() {
        let mut kept = json!(InstalledExtension::without_files(&meh_bundle::package(
            "browser"
        )));
        let removed = kept.as_object_mut().unwrap().remove("program");
        assert!(removed.is_some());
        let kept: InstalledExtension = serde_json::from_value(kept).unwrap();
        let permissions = RequestedPermissions::from_kept("browser", &kept).unwrap();
        let rows = format_all(&permissions);
        assert!(
            rows.iter().any(|item| item.starts_with(RUN_PROGRAM_LABEL)),
            "{rows:?}"
        );
    }

    #[test]
    fn update_marks_added_or_changed_capabilities_and_permissions_as_new() {
        let build = |say: bool, command: &str, screens: bool| RequestedPermissions {
            agent: None,
            provider: None,
            capabilities: Capability::from_brings(
                ExtensionCapabilities {
                    screens,
                    panel: true,
                    ..ExtensionCapabilities::default()
                },
                None,
            ),
            scopes: Scopes {
                changes: true,
                say,
                ..Scopes::default()
            },
            program: program(command),
            ..RequestedPermissions::default()
        };
        let previous = build(false, "node server.mjs", false);
        let new_rows = |next: RequestedPermissions| {
            let Asked { brings, may, .. } = diff_from(&next, &previous);
            let all = brings.into_iter().chain(may).filter(|item| item.is_new);
            all.map(|item| item.words).collect::<Vec<_>>()
        };
        assert!(new_rows(previous.clone()).is_empty());
        assert_eq!(
            new_rows(build(true, "node server.mjs", true)),
            ["Live screens", "Send messages and start threads"]
        );
        let other = build(false, "node other.mjs", false);
        assert_eq!(new_rows(other), ["Run a program on your devices"]);
    }

    #[test]
    fn author_read_paths_appear_in_detail_field() {
        let scopes = Scopes {
            read: Reads::Under(vec!["coverage/".into(), "lcov.info".into()]),
            ..Scopes::default()
        };
        let read = "Read some files in a thread's worktree: coverage/, lcov.info";
        assert_eq!(format_scopes(&scopes, None), [read]);
    }

    #[test]
    fn extension_tools_require_reapproval_when_added_changed_or_downgraded() {
        use meh_proto::extension::{Tool, ToolApproval, ToolTarget};

        let make = |tools: Vec<Tool>| RequestedPermissions {
            capabilities: Capability::from_brings(
                ExtensionCapabilities {
                    hosted_tools: !tools.is_empty(),
                    ..ExtensionCapabilities::default()
                },
                None,
            ),
            tools,
            ..RequestedPermissions::default()
        };
        let publish_always = Tool {
            name: "publish".into(),
            description: "Publish artifact".into(),
            input_schema: json!({"type": "object", "properties": {"artifact_id": {"type": "string"}}}),
            approval: ToolApproval::Always,
            target: Some(ToolTarget::Artifact),
        };
        let publish_none = Tool {
            approval: ToolApproval::None,
            ..publish_always.clone()
        };
        let status_none = Tool {
            name: "status".into(),
            description: "Check status".into(),
            input_schema: json!({"type": "object", "properties": {"artifact_id": {"type": "string"}}}),
            approval: ToolApproval::None,
            target: Some(ToolTarget::Artifact),
        };

        let base = make(vec![publish_always.clone()]);
        assert!(base.is_within(&base));
        assert!(!make(vec![publish_always.clone(), status_none.clone()]).is_within(&base));
        assert!(!make(vec![publish_none.clone()]).is_within(&base));
        assert!(base.is_within(&make(vec![publish_none.clone()])));
        let mut changed_desc = publish_always.clone();
        changed_desc.description = "Different description".into();
        assert!(!make(vec![changed_desc]).is_within(&base));
        let mut changed_schema = publish_always.clone();
        changed_schema.input_schema = json!({"type": "object", "properties": {}});
        assert!(!make(vec![changed_schema]).is_within(&base));
        let mut changed_target = publish_always.clone();
        changed_target.target = None;
        assert!(!make(vec![changed_target]).is_within(&base));
        assert!(make(vec![]).is_within(&base));
    }
}
