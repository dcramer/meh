use super::{
    Agent, Asks, Capabilities, Command, Host, Inspected, ItsSkills, Known, Launch, Launcher, Looks,
    NotSent, NotSignedIn, NotStarted, Plan, Reply, Running, SignIn, sessions, title,
};
use crate::{
    door::Door,
    harness::{KeyCheck, Runners, Runs, Shop, Starting, on_device},
    install::{self, Installer, Program},
    processes::{self, Environment},
    search_path,
};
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

#[derive(Clone, Debug)]
pub struct Programs {
    pub openai: String,
    pub installer: Arc<Installer>,
}

impl Programs {
    pub async fn need(&self, of: Harness) -> Result<Program, String> {
        self.installer.need(of).await.map_err(|error| {
            let is_outdated = self.installer.now().outdated.contains(&of);
            let what = if is_outdated { "update" } else { "install" };
            format!("couldn't {what} {}: {error}", of.name())
        })
    }

    pub fn ready(&self, of: Harness) -> Result<Program, String> {
        let ready = self.installer.ready(of);
        ready.ok_or_else(|| format!("{} isn't installed on this device yet", of.name()))
    }
}

struct Started {
    agent: Box<dyn Agent>,
    thread: ThreadId,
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
        handover: &'a str,
        content: &'a [Block],
        choice: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        self.agent.send(handover, content, choice)
    }

    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent> {
        self.agent.steer(handover, content)
    }

    fn may_begin_what_it_hasnt_read(&self) -> bool {
        self.agent.may_begin_what_it_hasnt_read()
    }

    fn interrupt(&self) -> Reply<'_, ()> {
        self.agent.interrupt()
    }

    fn close(&self) -> Reply<'_, ()> {
        self.agent.close()
    }

    fn end(&self) -> Reply<'_, ()> {
        Box::pin(end(&self.installer, self.thread, self.harness))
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

    fn can_make_way(&self) -> bool {
        self.agent.can_make_way()
    }

    fn is_outdated(&self) -> bool {
        let now = self.installer.ready(self.harness);
        now.is_some_and(|now| now.version > self.program.version)
    }
}

async fn end(installer: &Arc<Installer>, thread: ThreadId, harness: Harness) -> Result<(), String> {
    let installer = installer.clone();
    let end = move || {
        processes::stop_program(thread, |program| installer.is_copy_of(harness, program));
    };
    let ended = meh_telemetry::blocking(end).await;
    ended.map_err(|error| error.to_string())
}

const ANSWERS_WITHIN: Duration = Duration::from_secs(120);

pub struct Agents {
    shop: Shop,
    runners: Runners,
    profiles: Mutex<HashMap<ProfileId, (Harness, SignIn)>>,
    signed_out: Mutex<HashMap<ProfileId, Harness>>,
}

impl Agents {
    pub fn new(programs: Programs, host: Arc<dyn Host>, door: Arc<Door>) -> Self {
        Self {
            shop: Shop {
                programs,
                host,
                door,
            },
            runners: Runners::default(),
            profiles: Mutex::default(),
            signed_out: Mutex::default(),
        }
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
        let asking = self
            .runners
            .of(harness)
            .answer_once(&self.shop, &sign_in, &asked);
        let answer = tokio::time::timeout(title::WAIT, asking).await;
        let said = answer.unwrap_or_else(|_| Err("the model took too long".to_owned()))?;
        title::read(&said).ok_or_else(|| format!("the model answered {said:?}"))
    }

    async fn look_at(&self, harness: Harness, sign_in: &SignIn) -> Result<Inspected, String> {
        self.shop.programs.need(harness).await?;
        let runner = self.runners.of(harness);
        let (account, mut models) = runner.inspect(&self.shop, sign_in).await?;
        runner.mark_older(&mut models);
        Ok((account, models))
    }

    async fn ask_its_session(&self, asks: &Asks) -> Result<Known, String> {
        let (harness, sign_in) = self.profile(asks.profile)?;
        end(&self.shop.programs.installer, asks.thread, harness).await?;
        self.shop.programs.need(harness).await?;
        let runner = self.runners.of(harness);
        let known = runner.what_it_heard(&self.shop, &sign_in, asks).await?;
        let has_all = matches!(&known, Known::Has { handovers, .. }
            if handovers.len() == asks.handovers.len());
        if !has_all && let Some(why) = self.why_unreadable(asks.profile, &asks.session).await? {
            return Err(why);
        }
        Ok(known)
    }

    async fn why_unreadable(
        &self,
        profile: ProfileId,
        session: &str,
    ) -> Result<Option<String>, String> {
        let (harness, sign_in) = self.profile(profile)?;
        let (folder, session) = (sign_in.settings_folder(harness), session.to_owned());
        let looked =
            meh_telemetry::blocking(move || sessions::why_unreadable(harness, &folder, &session));
        looked.await.map_err(|error| error.to_string())
    }

    async fn list_skills(&self, looks: &Looks) -> Result<Vec<Skill>, String> {
        let (harness, sign_in) = self.profile(looks.profile)?;
        self.shop.programs.need(harness).await?;
        let runner = self.runners.of(harness);
        runner.skills(&self.shop, &sign_in, looks).await
    }

    async fn start(&self, launch: Launch) -> Result<Running, NotStarted> {
        if self.waits_for_a_sign_in(launch.profile).is_some() {
            return Ok(NotSignedIn::running());
        }
        let (harness, sign_in) = self.profile(launch.profile)?;
        let (program, path) = tokio::join!(
            self.shop.programs.need(harness),
            search_path::to_start(launch.thread)
        );
        let program = program?;
        let thread = launch.thread;
        end(&self.shop.programs.installer, thread, harness).await?;
        let mut environment = self.shop.door.environment(launch.thread, launch.port);
        environment.extend(path);
        let starting = Starting {
            launch,
            sign_in,
            program: program.clone(),
            environment,
        };
        let runner = self.runners.of(harness);
        let (agent, outputs) = runner.start(&self.shop, starting).await?;
        let started = Started {
            agent,
            thread,
            harness,
            program,
            installer: self.shop.programs.installer.clone(),
        };
        Ok((Box::new(started), outputs))
    }

    async fn is_really_gone(
        &self,
        profile: ProfileId,
        session: String,
    ) -> Result<NotStarted, String> {
        let why = self.why_unreadable(profile, &session).await?;
        let agent = self.profile(profile)?.0.name();
        Ok(why.map_or(NotStarted::SessionGone, |why| {
            format!("{agent} can't find this thread's session, but it may still be there. {why}")
                .into()
        }))
    }
}

async fn check_key(asks: &dyn Runs, key: &str) -> Result<(), String> {
    let http = meh_link::tls::internet()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let KeyCheck {
        company,
        asked,
        refused_with,
    } = asks.key_check(&http, key);
    let is_refused = |status: StatusCode| refused_with.contains(&status.as_u16());
    match asked.send().await {
        Ok(reply) if is_refused(reply.status()) => {
            Err(format!("{company} says that key doesn't work"))
        }
        Ok(reply) if reply.status().is_success() || reply.status() == 403 => Ok(()),
        Ok(reply) => Err(format!(
            "{company} couldn't check that key: {}",
            reply.status()
        )),
        Err(_) => Err(format!("couldn't reach {company} to check that key")),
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

    fn ask<'a>(&'a self, asks: &'a Asks) -> Reply<'a, Known> {
        Box::pin(async {
            let known = tokio::time::timeout(ANSWERS_WITHIN, self.ask_its_session(asks)).await;
            known.unwrap_or_else(|_| Err("it took too long to answer".to_owned()))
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
        self.shop.door.environment(thread, port)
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
            sessions::forget(harness, &sign_in.settings_folder(harness), session);
        }
    }

    fn plan(&self, name: &str) -> Plan {
        let (program, socket) = (&self.shop.door.program, self.shop.door.socket());
        let [program, socket] = [program, socket].map(|path| path.display().to_string());
        Plan {
            token: vec![program, "token".to_owned(), socket, name.to_owned()],
        }
    }

    fn sign_in(&self, harness: Harness, home: Option<&Path>) -> Result<Command, String> {
        let its = on_device(harness);
        let program = self.shop.programs.ready(harness)?.path;
        let mut command = vec![program.display().to_string()];
        command.extend(its.sign_in().iter().map(|arg| (*arg).to_owned()));
        let variable = its.home_variable().map(str::to_owned);
        let home = home.map(|home| home.display().to_string());
        let home = variable.zip(home);
        let browser = ("BROWSER".to_owned(), "true".to_owned());
        Ok((command, home.into_iter().chain([browser]).collect()))
    }

    fn sign_out(&self, harness: Harness, home: Option<&Path>) -> Option<String> {
        let program = self.shop.programs.ready(harness).ok()?;
        Some(sign_out_command(harness, &program.path, home))
    }

    fn agents(&self) -> Option<install::Agents> {
        Some(self.shop.programs.installer.now())
    }

    fn install(&self, harness: Harness) -> Reply<'_, ()> {
        Box::pin(async move { self.shop.programs.need(harness).await.map(drop) })
    }

    fn hear_newest(&self, newest: BTreeMap<String, String>) {
        let named = |of: Harness| Some((of, newest.get(of.name())?.parse().ok()?));
        let newest = Harness::ALL.into_iter().filter_map(named).collect();
        self.shop.programs.installer.hear_newest(&newest);
    }

    fn update(&self, harness: Harness) -> Result<(), String> {
        let asked = self.shop.programs.installer.ask_for_newest(harness);
        asked.map_err(|error| error.to_string())
    }

    fn node(&self) -> Reply<'_, PathBuf> {
        Box::pin(async move {
            let node = self.shop.programs.installer.need_node().await;
            let node = node.map_err(|error| format!("couldn't install Node: {error}"))?;
            Ok(node.to_owned())
        })
    }

    fn inspect<'a>(&'a self, harness: Harness, sign_in: &'a SignIn) -> Reply<'a, Inspected> {
        Box::pin(self.look_at(harness, sign_in))
    }

    fn check_key<'a>(&'a self, harness: Harness, key: &'a str) -> Reply<'a, ()> {
        Box::pin(check_key(self.runners.of(harness), key))
    }
}

fn sign_out_command(of: Harness, program: &Path, home: Option<&Path>) -> String {
    let its = on_device(of);
    let home = its.home_variable().zip(home);
    let home = home.map(|(variable, home)| format!("{variable}={}", for_a_shell(home)));
    let command = format!("{} {}", for_a_shell(program), its.sign_out());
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
        let folder = meh_testing::Folder::new();
        let mut sources = Sources::default();
        sources.npm.at = "http://127.0.0.1:1".to_owned();
        let node = folder.join("node");
        let programs = Programs {
            openai: String::new(),
            installer: Arc::new(Installer::new(folder.to_path_buf(), node, sources)),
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
