use super::{
    Agent, Capabilities, Command, Host, Inspected, ItsSkills, Launch, Launcher, Looks, NotSent,
    NotSignedIn, NotStarted, Plan, Reply, Running, SignIn,
    acp::SIGN_IN_NEEDED,
    acp_session::{self, Antigravity},
    claude_session::Sidecar,
    codex_session::{self, Codex, Options},
    plan, sessions,
    skills::in_packs,
    terms, title,
};
use crate::{
    door::Door,
    install::{self, Installer, Program},
    process::{Process, pipes},
    processes::Environment,
    rpc::{Incoming, Peer, RpcError},
    search_path,
};
use meh_link::release::Version;
use meh_proto::{
    content::Block,
    event::ModelChoice,
    id::{ProfileId, QuestionId, ThreadId},
    profile::Harness,
    skills::Skill,
};
use reqwest::StatusCode;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::mpsc;

#[derive(Clone, Debug)]
pub struct Programs {
    pub openai: String,
    pub installer: Arc<Installer>,
}

impl Programs {
    async fn need(&self, of: Harness) -> Result<Program, String> {
        self.installer.need(of).await.map_err(|error| {
            let is_outdated = self.installer.now().outdated.contains(&of);
            let what = if is_outdated { "update" } else { "install" };
            format!("couldn't {what} {}: {error}", of.name())
        })
    }

    fn ready(&self, of: Harness) -> Result<Program, String> {
        let ready = self.installer.ready(of);
        ready.ok_or_else(|| format!("{} isn't installed on this device yet", of.name()))
    }
}

struct Started {
    agent: Box<dyn Agent>,
    harness: Harness,
    program: Program,
    installer: Arc<Installer>,
}

impl Agent for Started {
    fn session(&self) -> String {
        self.agent.session()
    }

    fn capabilities(&self) -> Capabilities {
        self.agent.capabilities()
    }

    fn send<'a>(
        &'a mut self,
        content: &'a [Block],
        choice: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        self.agent.send(content, choice)
    }

    fn steer<'a>(&'a self, content: &'a [Block]) -> Reply<'a, (), NotSent> {
        self.agent.steer(content)
    }

    fn interrupt(&self) -> Reply<'_, ()> {
        self.agent.interrupt()
    }

    fn close(&self) -> Reply<'_, ()> {
        self.agent.close()
    }

    fn stop_task<'a>(&'a self, task: &'a str) -> Reply<'a, ()> {
        self.agent.stop_task(task)
    }

    fn answer(&self, question: QuestionId, answer: &str) -> Result<(), String> {
        self.agent.answer(question, answer)
    }

    fn skills(&self) -> Option<ItsSkills> {
        self.agent.skills()
    }

    fn is_signed_in(&self) -> bool {
        self.agent.is_signed_in()
    }

    fn can_rest(&self) -> bool {
        self.agent.can_rest()
    }

    fn is_outdated(&self) -> bool {
        let now = self.installer.ready(self.harness);
        now.is_some_and(|now| now.version > self.program.version)
    }
}

type Incomings = mpsc::UnboundedReceiver<Incoming>;

struct Vouched {
    by: (PathBuf, Option<Version>),
    settings: Vec<String>,
}

pub struct Agents {
    programs: Programs,
    host: Arc<dyn Host>,
    door: Arc<Door>,
    profiles: Mutex<HashMap<ProfileId, (Harness, SignIn)>>,
    signed_out: Mutex<HashMap<ProfileId, Harness>>,
    sidecar: tokio::sync::Mutex<Option<Arc<Sidecar>>>,
    vouched: tokio::sync::Mutex<Option<Vouched>>,
}

impl Agents {
    pub fn new(programs: Programs, host: Arc<dyn Host>, door: Arc<Door>) -> Self {
        Self {
            programs,
            host,
            door,
            profiles: Mutex::default(),
            signed_out: Mutex::default(),
            sidecar: Default::default(),
            vouched: Default::default(),
        }
    }

    async fn spare_codex(
        &self,
        sign_in: &SignIn,
        checking: bool,
    ) -> Result<(Process, Peer, Incomings), String> {
        let here = std::env::temp_dir();
        let codex = self.programs.ready(Harness::Codex)?;
        let settings = plan_settings(&codex, sign_in, checking).await?;
        let mut process = codex_session::spawn(&codex.path, sign_in, &here, None, &settings)
            .map_err(|e| format!("couldn't start Codex: {e}"))?;
        let (stdout, stdin) = pipes(&mut process)?;
        let (peer, incoming) = crate::rpc::connect(stdout, stdin, Some(terms::CODEX));
        Ok((Process::new(process), peer, incoming))
    }

    fn spare_antigravity(&self, sign_in: &SignIn) -> Result<(Process, Peer, Incomings), String> {
        let here = std::env::temp_dir();
        let program = self.programs.ready(Harness::Antigravity)?;
        let mut process = acp_session::spawn(&program, sign_in, &here, None)
            .map_err(|e| format!("couldn't start Antigravity: {e}"))?;
        let (stdout, stdin) = pipes(&mut process)?;
        let (peer, incoming) = crate::rpc::connect(stdout, stdin, Some(terms::ANTIGRAVITY));
        Ok((Process::new(process), peer, incoming))
    }

    fn waits_for_a_sign_in(&self, id: ProfileId) -> Option<Harness> {
        self.signed_out.lock().unwrap().get(&id).copied()
    }

    fn profile(&self, id: ProfileId) -> Result<(Harness, SignIn), String> {
        let profile = self.profiles.lock().unwrap().get(&id).cloned();
        profile.ok_or_else(|| "this profile isn't signed in on this device".to_owned())
    }

    async fn write_title(&self, profile: ProfileId, asked: &str) -> Result<String, String> {
        let (harness, sign_in) = self.profile(profile)?;
        let asked = title::ask(asked);
        let asking = async {
            match harness {
                Harness::ClaudeCode => Err("Claude Code names its own threads".to_owned()),
                Harness::Codex => {
                    let (_process, peer, incoming) = self.spare_codex(&sign_in, false).await?;
                    let say = |error: codex_session::SessionError| error.to_string();
                    codex_session::initialize(&peer, sign_in.api_key.as_deref())
                        .await
                        .map_err(say)?;
                    codex_session::ask_once(&peer, incoming, &asked)
                        .await
                        .map_err(say)
                }
                Harness::Antigravity => {
                    let (process, peer, incoming) = self.spare_antigravity(&sign_in)?;
                    let asking = async {
                        acp_session::initialize(&peer, &sign_in).await?;
                        acp_session::ask_once(&peer, incoming, &asked).await
                    };
                    let (title, session) = asking.await.map_err(|e| e.to_string())?;
                    process.end().await;
                    forget_session(harness, &sign_in, &session);
                    Ok(title)
                }
            }
        };
        let answer = tokio::time::timeout(title::WAIT, asking).await;
        let said = answer.unwrap_or_else(|_| Err("the model took too long".to_owned()))?;
        title::read(&said).ok_or_else(|| format!("the model answered {said:?}"))
    }

    async fn ask(&self, harness: Harness, sign_in: &SignIn) -> Result<Inspected, String> {
        self.programs.need(harness).await?;
        let inspected = match harness {
            Harness::ClaudeCode => {
                let sidecar = self.sidecar().await?;
                let claude = self.programs.ready(harness)?;
                let asked = sidecar.inspect(&claude, sign_in).await;
                asked.map_err(|e| e.to_string())?
            }
            Harness::Codex => {
                let (_process, peer, _incoming) = self.spare_codex(sign_in, true).await?;
                let read = async {
                    codex_session::initialize(&peer, sign_in.api_key.as_deref()).await?;
                    let account = codex_session::account(&peer, sign_in).await?;
                    Ok::<_, codex_session::SessionError>((
                        account,
                        codex_session::models(&peer).await?,
                    ))
                };
                read.await.map_err(|e| e.to_string())?
            }
            Harness::Antigravity => {
                let (process, peer, _incoming) = self.spare_antigravity(sign_in)?;
                let read = async {
                    acp_session::initialize(&peer, sign_in).await?;
                    acp_session::inspect(&peer, sign_in).await
                };
                let (account, models, session) = read.await.map_err(|e| e.to_string())?;
                process.end().await;
                if let Some(session) = session {
                    forget_session(harness, sign_in, &session);
                }
                (account, models)
            }
        };
        Ok(inspected)
    }

    async fn list_skills(&self, looks: &Looks) -> Result<Vec<Skill>, String> {
        let (harness, sign_in) = self.profile(looks.profile)?;
        self.programs.need(harness).await?;
        match harness {
            Harness::ClaudeCode => {
                let (sidecar, claude) = (self.sidecar().await?, self.programs.ready(harness)?);
                let asked = sidecar.skills(&claude, &sign_in, &looks.folder, &looks.packs);
                asked.await.map_err(|error| error.to_string())
            }
            Harness::Codex => {
                let (_process, peer, _incoming) = self.spare_codex(&sign_in, true).await?;
                let read = async {
                    codex_session::initialize(&peer, sign_in.api_key.as_deref()).await?;
                    codex_session::skills_in(&peer, &looks.folder, &looks.packs).await
                };
                read.await.map_err(|error| error.to_string())
            }
            Harness::Antigravity => Ok(in_packs(&looks.packs)),
        }
    }

    async fn sidecar(&self) -> Result<Arc<Sidecar>, String> {
        let mut slot = self.sidecar.lock().await;
        if let Some(sidecar) = slot.as_ref().filter(|s| !s.is_closed()) {
            return Ok(sidecar.clone());
        }
        let installer = &self.programs.installer;
        let sidecar = Sidecar::launch(installer.node(), &installer.sidecar(), self.host.clone())
            .map_err(|e| format!("couldn't start Claude Code: {e}"))?;
        Ok(slot.insert(Arc::new(sidecar)).clone())
    }

    async fn start(&self, launch: Launch) -> Result<Running, NotStarted> {
        if self.waits_for_a_sign_in(launch.profile).is_some() {
            return Ok(NotSignedIn::running());
        }
        let (harness, sign_in) = self.profile(launch.profile)?;
        let (program, path) = tokio::join!(
            self.programs.need(harness),
            search_path::to_start(launch.thread)
        );
        let program = program?;
        let mut environment = self.door.environment(launch.thread, launch.port);
        environment.extend(path);
        let (agent, outputs): Running = match harness {
            Harness::ClaudeCode => {
                let sidecar = self.sidecar().await?;
                let instructions = self.host.instructions(launch.thread);
                let (claude, outputs) = sidecar
                    .start(
                        &program,
                        launch,
                        &sign_in,
                        &environment,
                        instructions,
                        &self.door.program,
                    )
                    .await?;
                (Box::new(claude), outputs)
            }
            Harness::Codex => {
                let meh = codex_session::Meh {
                    program: &self.door.program,
                    environment,
                    servers: self.host.servers(launch.thread),
                };
                let codex = &program.path;
                let mut more = self.vouch(&program, &sign_in, &meh).await?;
                more.extend(plan_settings(&program, &sign_in, false).await?);
                let mut process =
                    codex_session::spawn(codex, &sign_in, &launch.folder, Some(&meh), &more)
                        .map_err(|e| format!("couldn't start Codex: {e}"))?;
                let (stdout, stdin) = pipes(&mut process)?;
                let process = Process::new(process);
                let options = Options {
                    folder: launch.folder,
                    resume: launch.resume,
                    choice: launch.choice,
                    config: meh.config(),
                    skills: self.host.skills(launch.thread).await,
                    on_plan: sign_in.plan.is_some(),
                    api_key: sign_in.api_key,
                };
                let (session, outputs) =
                    codex_session::Session::start(stdout, stdin, options).await?;
                (Box::new(Codex { session, process }), outputs)
            }
            Harness::Antigravity => {
                let hooked = acp_session::install_hooks(&settings_folder(harness, &sign_in));
                hooked.map_err(|e| format!("couldn't add meh's hooks to Antigravity: {e}"))?;
                let meh = acp_session::Meh {
                    program: &self.door.program,
                    environment,
                    servers: self.host.servers(launch.thread),
                };
                let mut process =
                    acp_session::spawn(&program, &sign_in, &launch.folder, Some(&meh))
                        .map_err(|e| format!("couldn't start Antigravity: {e}"))?;
                let (stdout, stdin) = pipes(&mut process)?;
                let process = Process::new(process);
                let options = acp_session::Options {
                    folder: launch.folder,
                    resume: launch.resume,
                    choice: launch.choice,
                    servers: meh.mcp_servers(),
                    skills: self.host.skills(launch.thread).await,
                    sign_in,
                };
                match acp_session::Session::start(stdout, stdin, options).await {
                    Ok((session, outputs)) => (Box::new(Antigravity { session, process }), outputs),
                    Err(acp_session::SessionError::Rpc(RpcError::Refused(SIGN_IN_NEEDED, ..))) => {
                        NotSignedIn::running()
                    }
                    Err(error) => return Err(error.into()),
                }
            }
        };
        let started = Started {
            agent,
            harness,
            program,
            installer: self.programs.installer.clone(),
        };
        Ok((Box::new(started), outputs))
    }

    async fn is_really_gone(
        &self,
        profile: ProfileId,
        session: String,
    ) -> Result<NotStarted, String> {
        let (harness, sign_in) = self.profile(profile)?;
        let folder = settings_folder(harness, &sign_in);
        let looked =
            meh_telemetry::blocking(move || sessions::why_unreadable(harness, &folder, &session));
        let why = looked.await.map_err(|error| error.to_string())?;
        let agent = harness.name();
        Ok(why.map_or(NotStarted::SessionGone, |why| {
            format!("{agent} can't find this thread's session, but it may still be there. {why}")
                .into()
        }))
    }

    async fn vouch(
        &self,
        codex: &Program,
        sign_in: &SignIn,
        meh: &codex_session::Meh<'_>,
    ) -> Result<Vec<String>, String> {
        let mut vouched = self.vouched.lock().await;
        let by = (codex.path.clone(), codex.version);
        if let Some(vouched) = vouched.as_ref().filter(|vouched| vouched.by == by) {
            return Ok(vouched.settings.clone());
        }
        let settings = codex_session::vouch(&codex.path, sign_in, meh).await;
        let settings = settings.map_err(|e| format!("couldn't start Codex: {e}"))?;
        *vouched = Some(Vouched {
            by,
            settings: settings.clone(),
        });
        Ok(settings)
    }
}

fn settings_folder(harness: Harness, sign_in: &SignIn) -> PathBuf {
    let folder = sign_in.home.clone();
    folder.unwrap_or_else(|| install::settings_folder(harness))
}

fn forget_session(harness: Harness, sign_in: &SignIn, session: &str) {
    sessions::forget(harness, &settings_folder(harness, sign_in), session);
}

async fn plan_settings(
    codex: &Program,
    sign_in: &SignIn,
    checking: bool,
) -> Result<Vec<String>, String> {
    let (Some(of), Some(home)) = (&sign_in.plan, &sign_in.home) else {
        return Ok(vec![]);
    };
    let version = codex.version.map(|version| version.to_string());
    let version = version.unwrap_or_else(|| "0.0.0".to_owned());
    plan::prepare(&codex.path, &version, sign_in, checking).await?;
    Ok(plan::settings(of, Some(&plan::models_file(home, &version))))
}

async fn check_key(harness: Harness, key: &str) -> Result<(), String> {
    let http = meh_link::tls::internet()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let (who, asked) = match harness {
        Harness::ClaudeCode => {
            let asked = http.get("https://api.anthropic.com/v1/models");
            (
                "Anthropic",
                asked
                    .header("x-api-key", key)
                    .header("anthropic-version", "2023-06-01"),
            )
        }
        Harness::Codex => (
            "OpenAI",
            http.get("https://api.openai.com/v1/models")
                .bearer_auth(key),
        ),
        Harness::Antigravity => (
            "Google",
            http.get("https://generativelanguage.googleapis.com/v1beta/models")
                .header("x-goog-api-key", key),
        ),
    };
    let is_refused = |status: StatusCode| {
        status == 401 || (harness == Harness::Antigravity && (status == 400 || status == 403))
    };
    match asked.send().await {
        Ok(reply) if is_refused(reply.status()) => Err(format!("{who} says that key doesn't work")),
        Ok(reply) if reply.status().is_success() || reply.status() == 403 => Ok(()),
        Ok(reply) => Err(format!("{who} couldn't check that key: {}", reply.status())),
        Err(_) => Err(format!("couldn't reach {who} to check that key")),
    }
}

impl Launcher for Agents {
    fn launch(&self, launch: Launch) -> Reply<'_, Running, NotStarted> {
        Box::pin(async move {
            let (profile, session) = (launch.profile, launch.resume.clone());
            match (self.start(launch).await, session) {
                (Err(NotStarted::SessionGone), Some(session)) => {
                    Err(self.is_really_gone(profile, session).await?)
                }
                (started, _) => started,
            }
        })
    }

    fn skills<'a>(&'a self, looks: &'a Looks) -> Reply<'a, Vec<Skill>> {
        Box::pin(self.list_skills(looks))
    }

    fn set_profile(&self, id: ProfileId, harness: Harness, sign_in: SignIn) {
        self.signed_out.lock().unwrap().remove(&id);
        self.profiles.lock().unwrap().insert(id, (harness, sign_in));
    }

    fn expect_sign_in(&self, id: ProfileId, harness: Harness) {
        self.signed_out.lock().unwrap().insert(id, harness);
    }

    fn harness(&self, id: ProfileId) -> Option<Harness> {
        self.profiles.lock().unwrap().get(&id).map(|(h, _)| *h)
    }

    fn is_ready(&self, id: ProfileId) -> bool {
        self.profiles.lock().unwrap().contains_key(&id)
    }

    fn title<'a>(&'a self, profile: ProfileId, asked: &'a str) -> Reply<'a, String> {
        Box::pin(self.write_title(profile, asked))
    }

    fn environment(&self, thread: ThreadId, port: Option<u16>) -> Environment {
        self.door.environment(thread, port)
    }

    fn sign_in_words(&self, profile: ProfileId, device: &str) -> String {
        if let Some(harness) = self.waits_for_a_sign_in(profile) {
            return format!("Sign in to {} on {device}", harness.short_name());
        }
        let Ok((harness, sign_in)) = self.profile(profile) else {
            return "Sign in again".to_owned();
        };
        let agent = harness.short_name();
        match sign_in {
            SignIn { cloud: Some(_), .. } => {
                format!("Sign in to Google Cloud on {device} again")
            }
            SignIn { plan: Some(_), .. } => "Sign in to ChatGPT again".to_owned(),
            SignIn {
                api_key: Some(_), ..
            } => format!("Enter a new API key for {agent}"),
            SignIn { as_it_is: true, .. } => {
                format!("{agent} couldn't sign in the way {device} is set up. Fix that there")
            }
            _ => format!("Sign in to {agent} on {device} again"),
        }
    }

    fn forget(&self, profile: ProfileId, session: &str) {
        if let Ok((harness, sign_in)) = self.profile(profile) {
            forget_session(harness, &sign_in, session);
        }
    }

    fn plan(&self, name: &str) -> Plan {
        let (program, socket) = (&self.door.program, self.door.socket());
        let [program, socket] = [program, socket].map(|path| path.display().to_string());
        Plan {
            api: self.programs.openai.clone(),
            token: vec![program, "token".to_owned(), socket, name.to_owned()],
        }
    }

    fn sign_in(&self, harness: Harness, home: Option<&Path>) -> Result<Command, String> {
        let args = match harness {
            Harness::ClaudeCode => &["auth", "login"],
            Harness::Codex => &["login", "--device-auth"],
            Harness::Antigravity => &["acp", "--login"],
        };
        let program = self.programs.ready(harness)?.path;
        let mut command = vec![program.display().to_string()];
        command.extend(args.iter().map(|arg| (*arg).to_owned()));
        let variable = home_variable(harness).map(str::to_owned);
        let home = home.map(|home| home.display().to_string());
        let home = variable.zip(home);
        let browser = ("BROWSER".to_owned(), "true".to_owned());
        Ok((command, home.into_iter().chain([browser]).collect()))
    }

    fn sign_out(&self, harness: Harness, home: Option<&Path>) -> Option<String> {
        let program = self.programs.ready(harness).ok()?;
        Some(sign_out_command(harness, &program.path, home))
    }

    fn agents(&self) -> Option<install::Agents> {
        Some(self.programs.installer.now())
    }

    fn install(&self, harness: Harness) -> Reply<'_, ()> {
        Box::pin(async move { self.programs.need(harness).await.map(drop) })
    }

    fn hear_newest(&self, newest: BTreeMap<String, String>) {
        let named = |of: Harness| Some((of, newest.get(of.name())?.parse().ok()?));
        let newest = Harness::ALL.into_iter().filter_map(named).collect();
        self.programs.installer.hear_newest(&newest);
    }

    fn update(&self, harness: Harness) -> Result<(), String> {
        let asked = self.programs.installer.ask_for_newest(harness);
        asked.map_err(|error| error.to_string())
    }

    fn node(&self) -> Reply<'_, PathBuf> {
        Box::pin(async move {
            let node = self.programs.installer.need_node().await;
            let node = node.map_err(|error| format!("couldn't install Node: {error}"))?;
            Ok(node.to_owned())
        })
    }

    fn inspect<'a>(&'a self, harness: Harness, sign_in: &'a SignIn) -> Reply<'a, Inspected> {
        Box::pin(self.ask(harness, sign_in))
    }

    fn check_key<'a>(&'a self, harness: Harness, key: &'a str) -> Reply<'a, ()> {
        Box::pin(check_key(harness, key))
    }
}

fn home_variable(of: Harness) -> Option<&'static str> {
    match of {
        Harness::ClaudeCode => Some("CLAUDE_CONFIG_DIR"),
        Harness::Codex => Some("CODEX_HOME"),
        Harness::Antigravity => None,
    }
}

fn sign_out_command(of: Harness, program: &Path, home: Option<&Path>) -> String {
    let home = home_variable(of).zip(home);
    let home = home.map(|(variable, home)| format!("{variable}={}", for_a_shell(home)));
    let args = match of {
        Harness::ClaudeCode => "auth logout",
        Harness::Codex | Harness::Antigravity => "logout",
    };
    let command = format!("{} {args}", for_a_shell(program));
    home.into_iter()
        .chain([command])
        .collect::<Vec<_>>()
        .join(" ")
}

fn for_a_shell(path: &Path) -> String {
    let path = path.display().to_string();
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "/._-+@".contains(c);
    if path.chars().all(is_plain) {
        path
    } else {
        format!("'{}'", path.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::{Sources, agent_versions::tests::pretend};

    #[tokio::test]
    async fn a_thread_that_cant_start_says_whether_its_agent_is_missing_or_too_old() {
        let folder = std::env::temp_dir().join(format!("meh-behind-{:x}", rand::random::<u64>()));
        let mut sources = Sources::default();
        sources.npm.at = "http://127.0.0.1:1".to_owned();
        let node = folder.join("node");
        let programs = Programs {
            openai: String::new(),
            installer: Arc::new(Installer::new(folder.clone(), node, sources)),
        };
        let why = async || programs.need(Harness::Codex).await.unwrap_err();
        assert_eq!(
            why().await,
            "couldn't install Codex: couldn't reach 127.0.0.1"
        );
        let old = folder.join("codex-0.149.0/vendor/here/bin");
        pretend(&old, "codex", "exit 1");
        assert_eq!(
            why().await,
            "couldn't update Codex: couldn't reach 127.0.0.1"
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn signing_out_is_one_command_for_the_folder_it_was_made_in() {
        let of = |harness, program: &str, home: Option<&str>| {
            sign_out_command(harness, Path::new(program), home.map(Path::new))
        };
        assert_eq!(of(Harness::Codex, "codex", None), "codex logout");
        assert_eq!(
            of(
                Harness::ClaudeCode,
                "claude",
                Some("/home/sam/.meh/accounts/claude-code-1")
            ),
            "CLAUDE_CONFIG_DIR=/home/sam/.meh/accounts/claude-code-1 claude auth logout"
        );
        assert_eq!(
            of(Harness::Codex, "/Users/sam o'neil/codex", Some("/tmp/$a")),
            r"CODEX_HOME='/tmp/$a' '/Users/sam o'\''neil/codex' logout"
        );
        assert_eq!(of(Harness::Antigravity, "agy", None), "agy logout");
    }
}
