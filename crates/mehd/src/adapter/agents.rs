use super::{
    Asks, Catalog, Command, Inspected, Known, Launch, NotStarted, Prepared, Reply,
    sessions::{self, Search},
    title,
};
use crate::{
    agent_socket::AgentSocket,
    commands::shim,
    harness::{
        Accounts, Described, KeyCheck, OneShotShop, Probes, ProbesSet, adapted::protocol::Files,
        model_service::Told, on_device,
    },
    install::{self, Installer, Program},
    local_device::SessionPlace,
    runner::{PlanSpec, ProgramSpec, Runtime, SessionSetup, SidecarSpec, SignInSpec, StartSession},
    search_path,
};
use meh_daemon_common::native_agents::uses_adapter;
use meh_link::{
    release::Version,
    scoped_http::{RedirectPolicy, ScopedHttpClient},
};
use meh_proto::{
    content::Block,
    event::ModelChoice,
    id::{ProfileId, ThreadId},
    profile::Harness,
    quota::Reading,
};
use reqwest::StatusCode;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use url::Url;

#[derive(Clone)]
pub struct Programs {
    pub openai: String,
    pub installer: Arc<Installer>,
}

impl Programs {
    pub async fn need(&self, of: Harness) -> Result<Program, String> {
        self.installer
            .need(of)
            .await
            .map_err(|error| self.describe_error(of, error))
    }

    pub async fn prepare_install(&self, of: Harness) -> Result<(), String> {
        self.installer
            .prepare_install(of)
            .await
            .map_err(|error| self.describe_error(of, error))
    }

    pub async fn install(&self, of: Harness) -> Result<Program, String> {
        self.installer
            .install(of)
            .await
            .map_err(|error| self.describe_error(of, error))
    }

    fn describe_error(&self, of: Harness, error: install::InstallError) -> String {
        match error {
            install::InstallError::Missing
            | install::InstallError::MissingWithUrl { .. }
            | install::InstallError::DiscoveredTooOld { .. } => {
                format!("{}: {error}", of.name())
            }
            other => {
                let is_outdated = self.installer.now().outdated.contains(&of);
                let what = if is_outdated { "update" } else { "install" };
                format!("couldn't {what} {}: {other}", of.name())
            }
        }
    }

    pub fn ready(&self, of: Harness) -> Result<Program, String> {
        let ready = self.installer.ready(of);
        ready.ok_or_else(|| format!("{} isn't installed on this device yet", of.name()))
    }
}

const ONLY_ON_THE_HOST: &str = "a session in a sandbox can't be asked yet";
const ANSWERS_WITHIN: Duration = Duration::from_secs(120);
const FORGETS_WITHIN: Duration = Duration::from_secs(30);

pub struct Agents {
    shop: OneShotShop,
    setup: Arc<dyn SessionSetup>,
    runtime: Arc<dyn Runtime>,
    probes: ProbesSet,
    profiles: Mutex<HashMap<ProfileId, (Harness, SignInSpec)>>,
    signed_out: Mutex<HashMap<ProfileId, (Harness, SignInSpec)>>,
    described: Mutex<Described>,
}

impl Agents {
    pub fn new(
        programs: Programs,
        setup: Arc<dyn SessionSetup>,
        agent_socket: Arc<AgentSocket>,
        runtime: Arc<dyn Runtime>,
    ) -> Self {
        Self {
            shop: OneShotShop {
                programs,
                agent_socket,
            },
            probes: ProbesSet::new(setup.clone()),
            setup,
            runtime,
            profiles: Mutex::default(),
            signed_out: Mutex::default(),
            described: Mutex::default(),
        }
    }

    fn accounts(&self, of: Harness) -> Box<dyn Accounts> {
        self.described.lock().unwrap().accounts(of)
    }

    fn folder(&self, of: Harness, sign_in: &SignInSpec) -> PathBuf {
        sign_in.folder(&*self.accounts(of))
    }

    fn with_the_persons_settings(&self, of: Harness, sign_in: SignInSpec) -> SignInSpec {
        let is_in_mehs_folder = sign_in.home.is_some() && !sign_in.as_it_is;
        let theirs = || is_in_mehs_folder.then(|| self.accounts(of).settings_folder());
        SignInSpec {
            settings_from: sign_in.settings_from.clone().or_else(theirs),
            ..sign_in
        }
    }

    fn waits_for_a_sign_in(&self, id: ProfileId) -> Option<(Harness, SignInSpec)> {
        self.signed_out.lock().unwrap().get(&id).cloned()
    }

    fn profile(&self, id: ProfileId) -> Result<(Harness, SignInSpec), String> {
        let profile = self.profiles.lock().unwrap().get(&id).cloned();
        profile.ok_or_else(|| "this profile isn't signed in on this device".to_owned())
    }

    fn signs_in_apart(
        &self,
        thread: ThreadId,
        id: ProfileId,
    ) -> Result<Option<(Harness, SignInSpec)>, String> {
        if !self.runtime.has_sandbox(thread)? {
            return Ok(None);
        }
        let on_its_plan = |(of, its): (Harness, SignInSpec)| (of, sandbox_plan_sign_in(its));
        let waits = self.waits_for_a_sign_in(id).map(on_its_plan);
        let its = waits.map_or_else(|| self.profile(id), Ok)?;
        Ok((!its.1.is_lent()
            && !its
                .1
                .who
                .as_ref()
                .is_some_and(meh_proto::profile::Account::is_shared))
        .then_some(its))
    }

    async fn with_host_proxy_if_needed(
        harness: Harness,
        sign_in: SignInSpec,
    ) -> Result<(SignInSpec, Option<crate::harness::adapted::Door>), String> {
        if uses_adapter(harness) {
            return Ok((sign_in, None));
        }
        let mut sign_in = sign_in;
        let Some(provider) = sign_in.provider.as_mut() else {
            return Ok((sign_in, None));
        };
        if provider.delivery != meh_harness::ProviderDelivery::HostProxy || provider.apis.is_empty()
        {
            return Ok((sign_in, None));
        }
        let api_kind = *provider.apis.keys().next().unwrap();
        let door = crate::harness::adapted::Door::open(
            provider.clone(),
            meh_daemon_common::internet::Internet::usual(),
            None,
        )
        .await
        .map_err(|error| format!("couldn't open provider proxy: {error}"))?;
        provider.api = door.url_for(api_kind);
        provider.key = door.word().to_owned();
        provider.headers.clear();
        Ok((sign_in, Some(door)))
    }

    async fn write_title(
        &self,
        (thread, profile): (ThreadId, ProfileId),
        model: &str,
        asked: &str,
        avoid: Option<&str>,
    ) -> Result<String, String> {
        let (harness, sign_in) = self.profile(profile)?;
        let sign_in = sign_in.for_thread(thread);
        let (sign_in, _door) = Self::with_host_proxy_if_needed(harness, sign_in).await?;
        let asked = title::ask_avoiding(asked, avoid);
        let probe = self.probes.of(harness);
        let asking = probe.answer_once(&self.shop, &sign_in, model, &asked);
        let answer = tokio::time::timeout(title::WAIT, asking).await;
        let said = answer.unwrap_or_else(|_| Err("the model took too long".to_owned()))?;
        title::read(&said).ok_or_else(|| format!("the model answered {said:?}"))
    }

    async fn read_limits(&self, profile: ProfileId) -> Result<Option<Vec<Reading>>, String> {
        if self.waits_for_a_sign_in(profile).is_some() {
            return Ok(None);
        }
        let (harness, sign_in) = self.profile(profile)?;
        let probe = self.probes.of(harness);
        let asking = probe.limits(&self.shop, &sign_in);
        let answer = tokio::time::timeout(ANSWERS_WITHIN, asking).await;
        answer.unwrap_or_else(|_| Err("it took too long to respond".to_owned()))
    }

    async fn look_at(&self, harness: Harness, sign_in: &SignInSpec) -> Result<Inspected, String> {
        self.shop.programs.need(harness).await?;
        let probe = self.probes.of(harness);
        let sign_in = self.with_the_persons_settings(harness, sign_in.clone());
        let (sign_in, _door) = Self::with_host_proxy_if_needed(harness, sign_in).await?;
        let (account, mut models) = probe.inspect(&self.shop, &sign_in).await?;
        meh_harness::models::mark_older_by_name(&mut models);
        Ok((account, models))
    }

    async fn ask_its_session(&self, asks: &Asks) -> Result<Known, String> {
        if self.runtime.has_sandbox(asks.thread)? {
            return Err(ONLY_ON_THE_HOST.to_owned());
        }
        let (harness, sign_in) = self.profile(asks.profile)?;
        let matcher = self.shop.programs.installer.program_match(harness);
        match matcher {
            Some(matcher) => {
                self.runtime
                    .stop_processes(&[asks.thread], Some(matcher))
                    .await?;
            }
            None => {
                let _ = self.runtime.stop_processes(&[asks.thread], None).await;
            }
        }
        self.shop.programs.need(harness).await?;
        self.bring(harness, &sign_in, &asks.session).await?;
        let probe = self.probes.of(harness);
        let known = probe.what_it_heard(&self.shop, &sign_in, asks).await?;
        let has_all = matches!(&known, Known::Has { handovers, .. }
            if handovers.len() == asks.handovers.len());
        if !has_all && let Some(why) = self.why_unreadable(asks.profile, &asks.session).await? {
            return Err(why);
        }
        Ok(known)
    }

    async fn bring(
        &self,
        harness: Harness,
        sign_in: &SignInSpec,
        session: &str,
    ) -> Result<(), String> {
        let (folder, session) = (self.folder(harness, sign_in), session.to_owned());
        let usual = self.accounts(harness).settings_folder();
        let brought = meh_telemetry::blocking(move || {
            sessions::bring(&*on_device(harness), &usual, &folder, &session)
        });
        let brought = brought.await.map_err(|error| error.to_string())?;
        brought.map_err(|why| may_still_be_there(harness, &why))
    }

    async fn forget_these(
        &self,
        harness: Harness,
        sign_in: &SignInSpec,
        sessions: &[String],
    ) -> Result<Vec<String>, String> {
        let probe = self.probes.of(harness);
        if let Some(gone) = probe.forget(&self.shop, sign_in, sessions).await? {
            return Ok(gone);
        }
        let mut gone = vec![];
        for session in sessions {
            match self.forget_files(harness, sign_in, session).await {
                Ok(()) => gone.push(session.clone()),
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "couldn't delete a session's files");
                }
            }
        }
        Ok(gone)
    }

    async fn forget_files(
        &self,
        harness: Harness,
        sign_in: &SignInSpec,
        session: &str,
    ) -> Result<(), String> {
        let probe = self.probes.of(harness);
        let files = probe.files_of(&self.shop, sign_in, session);
        let files = tokio::time::timeout(FORGETS_WITHIN, files).await;
        let files = files.unwrap_or_else(|_| Err("it took too long to respond".to_owned()))?;
        let (folder, session) = (self.folder(harness, sign_in), session.to_owned());
        let deleted = meh_telemetry::blocking(move || match files {
            Some(Files { records, leftovers }) => {
                sessions::delete(records.into_iter().chain(leftovers))
            }
            None => sessions::forget(&*on_device(harness), &folder, &session),
        });
        deleted.await.map_err(|error| error.to_string())?
    }

    async fn why_unreadable(
        &self,
        profile: ProfileId,
        session: &str,
    ) -> Result<Option<String>, String> {
        let (harness, sign_in) = self.profile(profile)?;
        let probe = self.probes.of(harness);
        let files = match probe.files_of(&self.shop, &sign_in, session).await {
            Ok(files) => files,
            Err(why) => return Ok(Some(why)),
        };
        let (folder, session) = (self.folder(harness, &sign_in), session.to_owned());
        let looked = meh_telemetry::blocking(move || match files {
            Some(its) => sessions::cant_be_read(Search::default(), &its.records),
            None => sessions::why_unreadable(&*on_device(harness), &folder, &session),
        });
        looked.await.map_err(|error| error.to_string())
    }

    async fn prepare_launch(&self, launch: Launch) -> Result<Prepared, NotStarted> {
        let apart = self.signs_in_apart(launch.thread, launch.profile)?;
        if apart.is_none() && self.waits_for_a_sign_in(launch.profile).is_some() {
            return Ok(Prepared::NotSignedIn);
        }
        let (harness, sign_in) = match apart {
            Some(its) => its,
            None => self.profile(launch.profile)?,
        };
        let adapter = match uses_adapter(harness) {
            true => Some(self.setup.adapter(harness, sign_in.clone()).await?),
            false => None,
        };
        let (program, path, skills, ()) = tokio::join!(
            self.shop.programs.need(harness),
            search_path::to_start(launch.thread),
            self.setup.skills(launch.thread),
            self.setup.prepare_servers(launch.thread),
        );
        let program = program?;
        let installer = &self.shop.programs.installer;
        let device = on_device(harness);
        let sidecar = device.needs_sidecar().then(|| SidecarSpec {
            node: installer.node().to_path_buf(),
            script: installer.sidecar(),
        });
        let path = path.map(|(_, value)| value);
        let path = path.or_else(|| std::env::var("PATH").ok());
        let commands = path.as_deref();
        let commands = commands.and_then(|path| self.setup.commands_in(path));
        let path = match &commands {
            Some(folder) => path.map(|path| shim::prepend_to_path(folder, &path)),
            None => path,
        };
        let shell = self.setup.shell(path.as_deref())?;
        let program_spec = ProgramSpec {
            path: program.path.clone(),
            version: program.version,
        };
        let paid_with = sign_in.paid_with();
        let sign_in = sign_in.for_thread(launch.thread);
        let models_file = match self.runtime.has_sandbox(launch.thread)? {
            true => {
                self.probes
                    .of(harness)
                    .prepare_models(&self.shop, &program_spec, &sign_in)
                    .await?
            }
            false => None,
        };
        let program_match = installer.program_match(harness);
        if program_match.is_some() {
            self.runtime
                .stop_processes(&[launch.thread], program_match.clone())
                .await?;
        }
        if let Some(session) = &launch.resume {
            self.bring(harness, &sign_in, session).await?;
        }
        let tools = self.setup.tools(&*device);
        let instructions = self.setup.instructions(launch.thread).to_owned();
        let servers = self.setup.servers(launch.thread);
        let spec = StartSession {
            thread: launch.thread,
            profile: Some(launch.profile),
            told: Told {
                environment: shell,
                ..Told::default()
            },
            models_file,
            harness,
            program: program_spec,
            sidecar,
            adapter,
            paid_with,
            sign_in,
            folder: launch.folder,
            title: launch.title,
            resume: launch.resume,
            counted: launch.counted,
            has_no_plans: launch.has_no_plans,
            choice: launch.choice,
            port: launch.port,
            path,
            commands,
            instructions,
            tools,
            servers,
            skills,
        };
        Ok(Prepared::Ready {
            spec: Box::new(spec),
            hold: Some(program),
        })
    }

    async fn is_really_gone(
        &self,
        profile: ProfileId,
        session: String,
    ) -> Result<NotStarted, String> {
        let why = self.why_unreadable(profile, &session).await?;
        let harness = self.profile(profile)?.0;
        Ok(why.map_or(NotStarted::SessionGone, |why| {
            may_still_be_there(harness, &why).into()
        }))
    }
}

fn may_still_be_there(of: Harness, why: &str) -> String {
    let agent = of.name();
    format!("{agent} can't find this thread's session, but it may still be there. {why}")
}

async fn check_key(asks: &dyn Probes, key: &str) -> Result<(), String> {
    let http = meh_link::tls::internet().timeout(Duration::from_secs(20));
    let http = ScopedHttpClient::made(http, RedirectPolicy::Never).map_err(|e| e.to_string())?;
    let check = asks.key_check(key);
    let KeyCheck {
        company,
        url,
        headers,
        refused_with,
    } = check.ok_or("this agent takes no key of its own")?;
    let at = Url::parse(url).map_err(|e| e.to_string())?;
    let doesnt_work = || format!("{company} rejected that key");
    let keyed = http.with(&at, headers).map_err(|_| doesnt_work())?;
    let is_refused = |status: StatusCode| refused_with.contains(&status.as_u16());
    match keyed.sends(http.client().get(at)).await {
        Ok(reply) if is_refused(reply.status()) => Err(doesnt_work()),
        Ok(reply) if reply.status().is_success() || reply.status() == 403 => Ok(()),
        Ok(reply) => Err(format!(
            "{company} couldn't check that key: {}",
            reply.status()
        )),
        Err(_) => Err(format!("couldn't reach {company} to check that key")),
    }
}

impl Catalog for Agents {
    fn prepare(&self, launch: Launch) -> Reply<'_, Prepared, NotStarted> {
        Box::pin(self.prepare_launch(launch))
    }

    fn why_session_gone(
        &self,
        thread: ThreadId,
        profile: ProfileId,
        session: String,
    ) -> Reply<'_, NotStarted> {
        Box::pin(async move {
            match self.runtime.has_sandbox(thread)? {
                true => Ok(NotStarted::SessionGone),
                false => self.is_really_gone(profile, session).await,
            }
        })
    }

    fn is_outdated(&self, harness: Harness, running: Option<Version>) -> bool {
        let now = self.shop.programs.installer.ready(harness);
        now.is_some_and(|now| now.version > running)
    }

    fn paid_with(&self, profile: ProfileId) -> Option<String> {
        self.profile(profile).ok()?.1.paid_with()
    }

    fn env_hash(&self, profile: ProfileId) -> Option<String> {
        self.waits_for_a_sign_in(profile)
            .or_else(|| self.profile(profile).ok())
            .map(|(_, sign_in)| sign_in.env_hash())
    }

    fn ask<'a>(&'a self, asks: &'a Asks) -> Reply<'a, Known> {
        Box::pin(async {
            let known = tokio::time::timeout(ANSWERS_WITHIN, self.ask_its_session(asks)).await;
            known.unwrap_or_else(|_| Err("it took too long to respond".to_owned()))
        })
    }

    fn about_skills(&self, thread: ThreadId, said: &[Block]) -> Option<String> {
        self.setup.about_skills(thread, said)
    }

    fn set_profile(&self, id: ProfileId, harness: Harness, sign_in: SignInSpec) {
        self.signed_out.lock().unwrap().remove(&id);
        let sign_in = self.with_the_persons_settings(harness, sign_in);
        self.profiles.lock().unwrap().insert(id, (harness, sign_in));
    }

    fn expect_sign_in(&self, id: ProfileId, harness: Harness, sign_in: SignInSpec) {
        let mut signed_out = self.signed_out.lock().unwrap();
        signed_out.insert(id, (harness, sign_in));
    }

    fn forget_keys(&self, profiles: &BTreeSet<ProfileId>) {
        let mut all = self.profiles.lock().unwrap();
        let gone = all.iter_mut().filter(|(id, _)| profiles.contains(id));
        for (_, (_, sign_in)) in gone {
            *sign_in = SignInSpec {
                home: sign_in.home.take(),
                ..SignInSpec::default()
            };
        }
    }

    fn harness(&self, id: ProfileId) -> Option<Harness> {
        self.profiles.lock().unwrap().get(&id).map(|(h, _)| *h)
    }

    fn is_ready(&self, id: ProfileId) -> bool {
        self.profiles.lock().unwrap().contains_key(&id)
    }

    fn has_model(&self, id: ProfileId, choice: &ModelChoice) -> Reply<'_, bool> {
        let (model, effort) = (choice.model.clone(), choice.effort.clone());
        Box::pin(async move {
            let (harness, sign_in) = self.profile(id)?;
            let (_, models) = self.look_at(harness, &sign_in).await?;
            Ok(models.iter().any(|known| {
                known.id == model
                    && effort
                        .as_ref()
                        .is_none_or(|effort| known.efforts.iter().any(|it| it == effort))
            }))
        })
    }

    fn limits(&self, profile: ProfileId) -> Reply<'_, Option<Vec<Reading>>> {
        Box::pin(self.read_limits(profile))
    }

    fn title<'a>(
        &'a self,
        of: (ThreadId, ProfileId),
        model: &'a str,
        asked: &'a str,
    ) -> Reply<'a, String> {
        Box::pin(self.write_title(of, model, asked, None))
    }

    fn suggest_title<'a>(
        &'a self,
        of: (ThreadId, ProfileId),
        model: &'a str,
        asked: &'a str,
        avoid: Option<&'a str>,
    ) -> Reply<'a, String> {
        Box::pin(self.write_title(of, model, asked, avoid))
    }

    fn sign_in_words(&self, thread: ThreadId, profile: ProfileId, device: &str) -> String {
        let apart = self.signs_in_apart(thread, profile);
        if let Ok(Some((harness, _))) = apart {
            let agent = harness.short_name();
            return format!("Sign in to {agent} on {device} for sandboxes");
        }
        let (harness, sign_in, is_waiting) = match self.waits_for_a_sign_in(profile) {
            Some((harness, sign_in)) => (harness, sign_in, true),
            None => match self.profile(profile) {
                Ok((harness, sign_in)) => (harness, sign_in, false),
                Err(_) => return "Sign in again".to_owned(),
            },
        };
        let agent = harness.short_name();
        match sign_in {
            SignInSpec { cloud: Some(_), .. } => {
                format!("Sign in to Google Cloud on {device} again")
            }
            SignInSpec { plan: Some(_), .. } => "Sign in to ChatGPT again".to_owned(),
            SignInSpec {
                provider: Some(its),
                ..
            } if its.is_oauth => format!("Sign in to {} again", its.name),
            SignInSpec {
                provider: Some(its),
                ..
            } => format!("Enter a new key for {}", its.name),
            SignInSpec {
                api_key: Some(_), ..
            }
            | SignInSpec {
                who: Some(meh_proto::profile::Account::ApiKey { .. }),
                ..
            } => format!("Enter a new API key for {agent}"),
            SignInSpec { as_it_is: true, .. } => {
                format!("{agent} couldn't sign in with the settings on {device}. Fix them there")
            }
            _ if is_waiting => format!("Sign in to {agent} on {device}"),
            _ => format!("Sign in to {agent} on {device} again"),
        }
    }

    fn forget<'a>(&'a self, profile: ProfileId, sessions: &'a [String]) -> Reply<'a, Vec<String>> {
        self.forget_at(profile, None, sessions)
    }

    fn forget_at<'a>(
        &'a self,
        profile: ProfileId,
        place: Option<&'a SessionPlace>,
        sessions: &'a [String],
    ) -> Reply<'a, Vec<String>> {
        Box::pin(async move {
            let (harness, sign_in) = match self.profile(profile) {
                Ok(its) => its,
                Err(why) => match place {
                    Some(place) => (
                        place.agent,
                        SignInSpec {
                            home: Some(place.folder.clone()),
                            ..SignInSpec::default()
                        },
                    ),
                    None => return Err(why),
                },
            };
            self.forget_these(harness, &sign_in, sessions).await
        })
    }

    fn plan(&self, name: &str) -> PlanSpec {
        PlanSpec {
            name: name.to_owned(),
            api: self.shop.programs.openai.clone(),
        }
    }

    fn sign_in(&self, harness: Harness, home: Option<&Path>) -> Result<Command, String> {
        let its = self.accounts(harness);
        let args = its.sign_in(home);
        if args.is_empty() {
            return Err(format!("{} has no sign-in of its own", harness.name()));
        }
        its.prepare_sign_in(home)?;
        let program = self.shop.programs.ready(harness)?.path;
        let mut command = vec![program.display().to_string()];
        command.extend(args);
        let connects = home.map(|_| its.connects_with(&its.settings_folder()));
        let variable = its.home_variable();
        let home = home.map(|home| home.display().to_string());
        let home = variable.zip(home);
        let browser = ("BROWSER".to_owned(), "true".to_owned());
        let set = its
            .sign_in_env()
            .into_iter()
            .chain(connects.into_iter().flatten())
            .chain(home)
            .chain([browser]);
        Ok((command, set.collect()))
    }

    fn cleared_env(&self, harness: Harness) -> Vec<String> {
        self.accounts(harness).cleared_env()
    }

    fn sign_out(&self, harness: Harness, home: Option<&Path>) -> Option<String> {
        let program = self.shop.programs.ready(harness).ok()?;
        sign_out_command(&*self.accounts(harness), &program.path, home)
    }

    fn agents(&self) -> Option<install::Agents> {
        Some(self.shop.programs.installer.now())
    }

    fn stop(&self) -> Reply<'_, ()> {
        Box::pin(async move {
            self.probes.stop().await;
            Ok(())
        })
    }

    fn prepare_install(&self, harness: Harness) -> Reply<'_, ()> {
        Box::pin(async move { self.shop.programs.prepare_install(harness).await })
    }

    fn install(&self, harness: Harness) -> Reply<'_, ()> {
        Box::pin(async move { self.shop.programs.install(harness).await.map(drop) })
    }

    fn set_managed(&self, harness: Harness, managed: bool) {
        self.shop.programs.installer.set_managed(harness, managed);
    }

    fn set_managed_all(&self, managed: BTreeSet<Harness>) {
        self.shop.programs.installer.set_managed_all(managed);
    }

    fn managed_agents(&self) -> BTreeSet<Harness> {
        self.shop.programs.installer.managed_agents()
    }

    fn notify_search_path_changed(&self) {
        self.shop.programs.installer.notify_search_path_changed();
    }

    fn tries_again(&self, harness: Harness) {
        self.shop.programs.installer.tries_again(harness);
    }

    fn hears_of_agents(&self, described: Described) {
        let specs = described.install_specs();
        *self.described.lock().unwrap() = described;
        self.shop.programs.installer.takes_specs(specs);
    }

    fn hear_newest(&self, newest: BTreeMap<String, String>) {
        let all = newest.iter();
        let all = all.filter_map(|(of, is)| Some((Harness::reported(of)?, is.parse().ok()?)));
        let newest = all.collect();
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

    fn inspect<'a>(&'a self, harness: Harness, sign_in: &'a SignInSpec) -> Reply<'a, Inspected> {
        Box::pin(self.look_at(harness, sign_in))
    }

    fn check_key<'a>(&'a self, harness: Harness, key: &'a str) -> Reply<'a, ()> {
        Box::pin(async move { check_key(&*self.probes.of(harness), key).await })
    }
}

fn sign_out_command(its: &dyn Accounts, program: &Path, home: Option<&Path>) -> Option<String> {
    let args = its.sign_out(home);
    let args: Vec<_> = args.iter().map(|arg| for_a_shell(Path::new(arg))).collect();
    if args.is_empty() {
        let folder = home.filter(|_| its.home_variable().is_some())?;
        return Some(format!("rm -rf {}", for_a_shell(folder)));
    }
    let home = home.and_then(|home| its.home_for_a_command(home));
    let home = home.map(|(variable, home)| format!("{variable}={}", for_a_shell(&home)));
    let all = home.into_iter().chain([for_a_shell(program)]).chain(args);
    Some(all.collect::<Vec<_>>().join(" "))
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

fn sandbox_plan_sign_in(its: SignInSpec) -> SignInSpec {
    SignInSpec {
        on_plan: true,
        who: its.who,
        env: its.env,
        ..SignInSpec::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        adapter::Work,
        processes::{Environment, Uses},
        runner::{
            AdapterSpec, CallContext, HostCall, ProgramMatch, RunningScript, StartResult,
            StartScript,
        },
    };
    use meh_daemon_common::agent_releases::tests::where_codex_is;
    use meh_proto::{event::ModelChoice, usage_totals::UsageTotals};
    use meh_testing::write_stub_script;
    use serde_json::Value;
    use std::io::Write;

    struct DummySetup {
        shell_error: Option<&'static str>,
    }

    impl HostCall for DummySetup {
        fn call(&self, _: ThreadId, _: CallContext, _: String, _: Value) -> Work<Value> {
            Box::pin(async { Value::Null })
        }
    }

    impl SessionSetup for DummySetup {
        fn tools(&self, _: &dyn meh_harness::OnDevice) -> Value {
            Value::Array(vec![])
        }

        fn shell(&self, _: Option<&str>) -> Result<Environment, String> {
            match self.shell_error {
                Some(error) => Err(error.to_owned()),
                None => Ok(Environment::new()),
            }
        }
    }

    struct DyingAgentRuntime {
        old_record: PathBuf,
        tail: &'static str,
        fail_stop: Option<&'static str>,
        sandboxed: bool,
        stopped: Mutex<Vec<(Vec<ThreadId>, Option<ProgramMatch>)>>,
    }

    impl Runtime for DyingAgentRuntime {
        fn has_sandbox(&self, _: ThreadId) -> Result<bool, String> {
            Ok(self.sandboxed)
        }
        fn start_session(&self, _: StartSession) -> Reply<'_, StartResult> {
            Box::pin(async { Err("unused".to_owned()) })
        }

        fn start_script(&self, _: StartScript) -> Reply<'_, RunningScript> {
            Box::pin(async { Err("unused".to_owned()) })
        }

        fn stop_processes<'a>(
            &'a self,
            threads: &'a [ThreadId],
            program_match: Option<ProgramMatch>,
        ) -> Reply<'a, ()> {
            let threads = threads.to_vec();
            Box::pin(async move {
                self.stopped.lock().unwrap().push((threads, program_match));
                if let Some(error) = self.fail_stop {
                    return Err(error.to_owned());
                }
                if let Some(parent) = self.old_record.parent() {
                    std::fs::create_dir_all(parent).unwrap();
                }
                let mut file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&self.old_record)
                    .unwrap();
                file.write_all(self.tail.as_bytes()).unwrap();
                Ok(())
            })
        }

        fn uses(&self) -> Reply<'_, Uses> {
            Box::pin(async { Ok(Uses::default()) })
        }

        fn runners(&self) -> Vec<u32> {
            vec![]
        }
    }

    fn codex_launch(
        thread: ThreadId,
        profile: ProfileId,
        folder: PathBuf,
        session: &str,
    ) -> Launch {
        Launch {
            thread,
            title: None,
            profile,
            folder,
            resume: Some(session.to_owned()),
            counted: UsageTotals::default(),
            has_no_plans: false,
            choice: ModelChoice {
                model: "gpt-5".to_owned(),
                effort: None,
            },
            port: None,
        }
    }

    #[tokio::test]
    async fn prepare_stops_old_processes_before_bringing_session_records() {
        let folder = meh_testing::TestDir::new();
        let old_dir = folder.join("old");
        let new_dir = folder.join("new");
        let work_dir = folder.join("work");
        std::fs::create_dir_all(&work_dir).unwrap();
        let session = "d0fb1689-3cd8-416a-84e2-8985d3fab080";
        let rel = format!("sessions/2026/01/01/rollout-{session}.jsonl");
        let old_record = old_dir.join(&rel);
        let new_record = new_dir.join(&rel);
        std::fs::create_dir_all(old_record.parent().unwrap()).unwrap();
        std::fs::write(&old_record, "turn 1\n").unwrap();
        unsafe { std::env::set_var("CODEX_HOME", &old_dir) };

        let binary_dir = folder.join("codex-99.0.0").join(where_codex_is());
        write_stub_script(&binary_dir, "codex", "exit 0");
        let installer = Arc::new(Installer::new(folder.to_path_buf(), folder.join("node")));
        let expected_match = installer.program_match(Harness::Codex);
        let programs = Programs {
            openai: String::new(),
            installer,
        };
        let runtime = Arc::new(DyingAgentRuntime {
            old_record: old_record.clone(),
            tail: "turn 1 tail\n",
            fail_stop: None,
            sandboxed: false,
            stopped: Mutex::default(),
        });
        let agents = Agents::new(
            programs,
            Arc::new(DummySetup { shell_error: None }),
            AgentSocket::new(&folder, folder.join("mehd")),
            runtime.clone(),
        );
        let profile = ProfileId::made_at(1);
        let thread = ThreadId::made_at(2);
        agents.set_profile(
            profile,
            Harness::Codex,
            SignInSpec {
                home: Some(new_dir),
                ..SignInSpec::default()
            },
        );
        let prepared = agents
            .prepare(codex_launch(thread, profile, work_dir, session))
            .await
            .unwrap();
        assert!(matches!(prepared, Prepared::Ready { .. }));
        assert_eq!(
            runtime.stopped.lock().unwrap().as_slice(),
            &[(vec![thread], expected_match)]
        );
        assert!(!old_record.exists());
        assert_eq!(
            std::fs::read_to_string(&new_record).unwrap(),
            "turn 1\nturn 1 tail\n"
        );
    }

    #[tokio::test]
    async fn failed_prepare_does_not_stop_processes_and_failed_stop_does_not_bring_records() {
        let folder = meh_testing::TestDir::new();
        let old_dir = folder.join("old");
        let new_dir = folder.join("new");
        let work_dir = folder.join("work");
        std::fs::create_dir_all(&work_dir).unwrap();
        let session = "d0fb1689-3cd8-416a-84e2-8985d3fab080";
        let rel = format!("sessions/2026/01/01/rollout-{session}.jsonl");
        let old_record = old_dir.join(&rel);
        let new_record = new_dir.join(&rel);
        std::fs::create_dir_all(old_record.parent().unwrap()).unwrap();
        std::fs::write(&old_record, "turn 1\n").unwrap();
        unsafe { std::env::set_var("CODEX_HOME", &old_dir) };

        let binary_dir = folder.join("codex-99.0.0").join(where_codex_is());
        write_stub_script(&binary_dir, "codex", "exit 0");
        let installer = Arc::new(Installer::new(folder.to_path_buf(), folder.join("node")));
        let programs = Programs {
            openai: String::new(),
            installer,
        };
        let profile = ProfileId::made_at(1);
        let thread = ThreadId::made_at(2);
        let sign_in = SignInSpec {
            home: Some(new_dir),
            ..SignInSpec::default()
        };

        let runtime = Arc::new(DyingAgentRuntime {
            old_record: old_record.clone(),
            tail: "turn 1 tail\n",
            fail_stop: None,
            sandboxed: false,
            stopped: Mutex::default(),
        });
        let agents = Agents::new(
            programs.clone(),
            Arc::new(DummySetup {
                shell_error: Some("broken shell"),
            }),
            AgentSocket::new(&folder, folder.join("mehd")),
            runtime.clone(),
        );
        agents.set_profile(profile, Harness::Codex, sign_in.clone());
        let err = agents
            .prepare(codex_launch(thread, profile, work_dir.clone(), session))
            .await
            .err()
            .unwrap();
        assert_eq!(err.to_string(), "broken shell");
        assert!(runtime.stopped.lock().unwrap().is_empty());
        assert!(old_record.exists() && !new_record.exists());

        let runtime = Arc::new(DyingAgentRuntime {
            old_record: old_record.clone(),
            tail: "turn 1 tail\n",
            fail_stop: Some("stop failed"),
            sandboxed: false,
            stopped: Mutex::default(),
        });
        let agents = Agents::new(
            programs,
            Arc::new(DummySetup { shell_error: None }),
            AgentSocket::new(&folder, folder.join("mehd")),
            runtime.clone(),
        );
        agents.set_profile(profile, Harness::Codex, sign_in);
        let err = agents
            .prepare(codex_launch(thread, profile, work_dir, session))
            .await
            .err()
            .unwrap();
        assert_eq!(err.to_string(), "stop failed");
        assert_eq!(runtime.stopped.lock().unwrap().len(), 1);
        assert!(old_record.exists() && !new_record.exists());
    }

    #[tokio::test]
    async fn sandboxed_prepare_prepares_codex_models_before_stopping_processes() {
        let folder = meh_testing::TestDir::new();
        let old_dir = folder.join("old");
        let new_dir = folder.join("new");
        let work_dir = folder.join("work");
        std::fs::create_dir_all(&work_dir).unwrap();
        let session = "d0fb1689-3cd8-416a-84e2-8985d3fab080";
        let rel = format!("sessions/2026/01/01/rollout-{session}.jsonl");
        let old_record = old_dir.join(&rel);
        std::fs::create_dir_all(old_record.parent().unwrap()).unwrap();
        std::fs::write(&old_record, "turn 1\n").unwrap();
        unsafe { std::env::set_var("CODEX_HOME", &old_dir) };

        let binary_dir = folder.join("codex-99.0.0").join(where_codex_is());
        write_stub_script(&binary_dir, "codex", "exit 0");
        let installer = Arc::new(Installer::new(folder.to_path_buf(), folder.join("node")));
        let programs = Programs {
            openai: String::new(),
            installer,
        };
        let runtime = Arc::new(DyingAgentRuntime {
            old_record: old_record.clone(),
            tail: "turn 1 tail\n",
            fail_stop: None,
            sandboxed: true,
            stopped: Mutex::default(),
        });
        let agents = Agents::new(
            programs,
            Arc::new(DummySetup { shell_error: None }),
            AgentSocket::new(&folder, folder.join("mehd")),
            runtime.clone(),
        );
        let profile = ProfileId::made_at(1);
        let thread = ThreadId::made_at(2);
        let sign_in = SignInSpec {
            home: Some(new_dir.clone()),
            plan: Some(agents.plan("codex-chatgpt-one")),
            ..SignInSpec::default()
        };
        agents.set_profile(profile, Harness::Codex, sign_in);

        let err = agents
            .prepare(codex_launch(thread, profile, work_dir.clone(), session))
            .await
            .err()
            .unwrap();
        assert!(
            err.to_string().contains("Codex didn't list its models"),
            "missing models catalog fails prepare: {err}"
        );
        assert!(
            runtime.stopped.lock().unwrap().is_empty(),
            "failed prepare_models must not stop existing processes"
        );
        assert!(old_record.exists());

        let bundled = serde_json::json!({"models": [{
            "slug": "gpt-6.3-astra",
            "multi_agent_version": "v2",
            "input_modalities": ["text", "image", "audio"],
        }]});
        write_stub_script(&binary_dir, "codex", &format!("printf '%s' '{bundled}'"));
        let Prepared::Ready { spec, .. } = agents
            .prepare(codex_launch(thread, profile, work_dir, session))
            .await
            .unwrap()
        else {
            panic!("expected ready");
        };
        let prepared_file = spec
            .models_file
            .expect("sandboxed Codex plan launch carries its prepared models file");
        let kept: Value = serde_json::from_slice(&std::fs::read(&prepared_file).unwrap()).unwrap();
        assert_eq!(kept["models"][0]["multi_agent_version"], "v1");
        assert_eq!(
            kept["models"][0]["input_modalities"],
            serde_json::json!(["text", "image"])
        );
    }

    #[tokio::test]
    async fn a_thread_that_cant_start_says_whether_its_agent_is_missing_or_too_old() {
        let folder = meh_testing::TestDir::new();
        let installer = Installer::new(folder.to_path_buf(), folder.join("node"));
        installer.asks(Box::new(|_| {
            Box::pin(async { Err("couldn't reach 127.0.0.1".to_owned()) })
        }));
        let programs = Programs {
            openai: String::new(),
            installer: Arc::new(installer),
        };
        let why = async || programs.need(Harness::Codex).await.unwrap_err();
        assert_eq!(
            why().await,
            "couldn't install Codex: couldn't reach 127.0.0.1"
        );
        let old = folder.join("codex-0.149.0").join(where_codex_is());
        write_stub_script(&old, "codex", "exit 1");
        assert_eq!(
            why().await,
            "couldn't update Codex: couldn't reach 127.0.0.1"
        );
    }

    #[test]
    fn signing_out_is_one_command_for_the_folder_it_was_made_in() {
        let of = |harness, program: &str, home: Option<&str>| {
            let its = Described::default().accounts(harness);
            sign_out_command(&*its, Path::new(program), home.map(Path::new)).unwrap()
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
        let root = meh_testing::TestDir::new();
        let home = root.join("antigravity");
        let kept = home.join(".gemini");
        let cli = kept.join("antigravity-cli");
        std::fs::create_dir_all(&cli).unwrap();
        let kept_str = kept.to_str().unwrap();
        assert_eq!(
            of(Harness::Antigravity, "agy", Some(kept_str)),
            "agy logout"
        );
        std::fs::write(cli.join("antigravity-oauth-token"), "token").unwrap();
        let signs_out = of(Harness::Antigravity, "agy", Some(kept_str));
        if cfg!(target_os = "macos") {
            assert_eq!(signs_out, "agy logout", "its keychain has just the one");
        } else {
            assert_eq!(signs_out, format!("HOME={} agy logout", for_a_shell(&home)));
        }
        let copilot = Harness::added("copilot").unwrap();
        let copilot_agent = meh_proto::extension::InstalledExtension::without_files(
            &meh_bundle::package("copilot"),
        )
        .agent_with_an_adapter()
        .unwrap();
        let copilot_accounts = crate::harness::adapted::Accounts(copilot, Some(copilot_agent));
        assert_eq!(
            sign_out_command(
                &copilot_accounts,
                Path::new("copilot"),
                Some(Path::new("/home/sam/.meh/accounts/copilot")),
            )
            .as_deref(),
            Some("rm -rf /home/sam/.meh/accounts/copilot")
        );
        assert_eq!(
            sign_out_command(&copilot_accounts, Path::new("copilot"), None),
            None
        );
    }

    #[test]
    fn sandbox_plan_sign_in_preserves_profile_env() {
        let env: BTreeMap<String, String> =
            [("ACME_WINDOW".to_owned(), "400000".to_owned())].into();
        let spec = sandbox_plan_sign_in(SignInSpec {
            home: Some(PathBuf::from("/host/only")),
            who: Some(meh_proto::profile::Account::Subscription {
                email: Some("dana@acme.dev".into()),
                plan: None,
                organization: None,
            }),
            env: env.clone(),
            ..SignInSpec::default()
        });
        assert!(spec.on_plan);
        assert!(spec.home.is_none());
        assert_eq!(spec.env, env);
    }

    #[tokio::test]
    async fn host_proxy_helper_skips_adapted_agents_so_key_and_headers_stay_intact() {
        let pi = Harness::added("pi").unwrap();
        let spec = SignInSpec {
            provider: Some(crate::runner::ProviderSpec {
                id: "openrouter".into(),
                name: "OpenRouter".into(),
                api: "https://openrouter.ai/api/v1".into(),
                apis: [(
                    meh_proto::extension::Api::Messages,
                    "https://openrouter.ai/api/v1".into(),
                )]
                .into(),
                key: "sk-or-real-key".into(),
                headers: [("x-session".into(), "abc".into())].into(),
                delivery: meh_harness::ProviderDelivery::HostProxy,
                ..crate::runner::ProviderSpec::default()
            }),
            ..SignInSpec::default()
        };
        let (out, door) = Agents::with_host_proxy_if_needed(pi, spec).await.unwrap();
        assert!(door.is_none());
        let provider = out.provider.unwrap();
        assert_eq!(provider.key, "sk-or-real-key");
        assert_eq!(
            provider.headers.get("x-session").map(String::as_str),
            Some("abc")
        );
    }

    const OWN_SESSION: &str = "019da681-1ae0-76b0-9d70-bf5ca4ed5d74";
    const OTHER_SESSION: &str = "019d9c14-2b09-7e83-af9d-ee0eebf26090";

    struct SwitchedSetup {
        off: std::sync::atomic::AtomicBool,
        folder: PathBuf,
        node: PathBuf,
        script: PathBuf,
        seen: Mutex<Option<SignInSpec>>,
    }

    impl HostCall for SwitchedSetup {
        fn call(&self, _: ThreadId, _: CallContext, _: String, _: Value) -> Work<Value> {
            Box::pin(async { Value::Null })
        }
    }

    impl SessionSetup for SwitchedSetup {
        fn tools(&self, _: &dyn meh_harness::OnDevice) -> Value {
            Value::Array(vec![])
        }

        fn adapter(&self, _: Harness, sign_in: SignInSpec) -> Work<Result<AdapterSpec, String>> {
            *self.seen.lock().unwrap() = Some(sign_in);
            let off = self.off.load(std::sync::atomic::Ordering::Relaxed);
            let (folder, node, script) =
                (self.folder.clone(), self.node.clone(), self.script.clone());
            Box::pin(async move {
                if off {
                    return Err("small was removed".to_owned());
                }
                Ok(AdapterSpec {
                    name: "Small".to_owned(),
                    command: node,
                    args: vec![script.display().to_string()],
                    keeps_in: folder,
                    ..AdapterSpec::default()
                })
            })
        }
    }

    fn node_in_path() -> PathBuf {
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path)
            .map(|dir| dir.join("node"))
            .find(|file| file.is_file())
            .unwrap_or_else(|| PathBuf::from("node"))
    }

    fn simple_agents(setup: Arc<dyn SessionSetup>) -> Agents {
        let folder = meh_testing::TestDir::new();
        let installer = Arc::new(Installer::new(folder.join("agents"), folder.join("node")));
        let programs = Programs {
            openai: String::new(),
            installer,
        };
        let runtime = Arc::new(DyingAgentRuntime {
            old_record: folder.join("old"),
            tail: "",
            fail_stop: None,
            sandboxed: false,
            stopped: Mutex::default(),
        });
        Agents::new(
            programs,
            setup,
            AgentSocket::new(&folder, folder.join("mehd")),
            runtime,
        )
    }

    fn small_agents(
        folder: &meh_testing::TestDir,
        kept: PathBuf,
        off: bool,
    ) -> (Agents, Arc<SwitchedSetup>) {
        let agents_dir = folder.join("agents");
        let program_dir = agents_dir.join("small");
        std::fs::create_dir_all(&program_dir).unwrap();
        std::fs::write(program_dir.join("program"), "small\n").unwrap();
        write_stub_script(&program_dir, "small", "exit 0");
        let script = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("tests/all/adapted/agent.mjs");
        let setup = Arc::new(SwitchedSetup {
            off: std::sync::atomic::AtomicBool::new(off),
            folder: kept,
            node: node_in_path(),
            script,
            seen: Mutex::default(),
        });
        let installer = Arc::new(Installer::given(agents_dir, setup.node.clone()));
        let programs = Programs {
            openai: String::new(),
            installer,
        };
        let runtime = Arc::new(DyingAgentRuntime {
            old_record: folder.join("old"),
            tail: "",
            fail_stop: None,
            sandboxed: false,
            stopped: Mutex::default(),
        });
        let agents = Agents::new(
            programs,
            setup.clone(),
            AgentSocket::new(&folder.join("run"), folder.join("mehd")),
            runtime,
        );
        (agents, setup)
    }

    #[tokio::test]
    async fn a_sessions_files_go_by_agent_and_folder_without_a_profile_or_sign_in() {
        let folder = meh_testing::TestDir::new();
        let account = folder.join("account");
        let projects = account.join("projects/-home-dana-api");
        std::fs::create_dir_all(&projects).unwrap();
        let own = projects.join(format!("{OWN_SESSION}.jsonl"));
        let other = projects.join(format!("{OTHER_SESSION}.jsonl"));
        let history = account.join("history.jsonl");
        for file in [&own, &other, &history] {
            std::fs::write(file, "{}").unwrap();
        }
        let agents = simple_agents(Arc::new(DummySetup { shell_error: None }));
        let profile = ProfileId::made_at(1);
        let place = SessionPlace {
            agent: Harness::ClaudeCode,
            folder: account,
        };
        let gone = agents
            .forget_at(profile, Some(&place), &[OWN_SESSION.to_owned()])
            .await
            .unwrap();
        assert_eq!(gone, [OWN_SESSION]);
        assert!(!own.exists());
        assert!(other.exists());
        assert!(history.exists());
        let again = agents
            .forget_at(profile, Some(&place), &[OWN_SESSION.to_owned()])
            .await
            .unwrap();
        assert_eq!(
            again,
            [OWN_SESSION],
            "a session already gone counts as gone"
        );
    }

    #[tokio::test]
    async fn a_session_whose_extension_is_off_is_kept_until_it_can_be_deleted() {
        let folder = meh_testing::TestDir::new();
        let kept = folder.join("kept");
        std::fs::create_dir_all(&kept).unwrap();
        let file = kept.join(format!("{OWN_SESSION}.jsonl"));
        std::fs::write(&file, "{}").unwrap();
        let (agents, setup) = small_agents(&folder, kept.clone(), true);
        let profile = ProfileId::made_at(1);
        let small = Harness::added("small").unwrap();
        let place = SessionPlace {
            agent: small,
            folder: kept,
        };
        let gone = agents
            .forget_at(profile, Some(&place), &[OWN_SESSION.to_owned()])
            .await
            .unwrap();
        assert!(gone.is_empty(), "it can't know the files while it's off");
        assert!(file.is_file());

        setup.off.store(false, std::sync::atomic::Ordering::Relaxed);
        let gone = agents
            .forget_at(profile, Some(&place), &[OWN_SESSION.to_owned()])
            .await
            .unwrap();
        assert_eq!(gone, [OWN_SESSION]);
        assert!(!file.exists());
    }

    #[tokio::test]
    async fn a_signed_in_profile_keeps_its_real_sign_in_for_cleanup() {
        let folder = meh_testing::TestDir::new();
        let kept = folder.join("kept");
        std::fs::create_dir_all(&kept).unwrap();
        let file = kept.join(format!("{OWN_SESSION}.jsonl"));
        std::fs::write(&file, "{}").unwrap();
        let (agents, setup) = small_agents(&folder, kept.clone(), false);
        let profile = ProfileId::made_at(1);
        let small = Harness::added("small").unwrap();
        let real = SignInSpec {
            home: Some(folder.join("real-home")),
            api_key: None,
            plan: None,
            provider: Some(crate::runner::ProviderSpec {
                id: "acme".into(),
                name: "Acme".into(),
                key: "sk-acme".into(),
                api: "https://acme.dev".into(),
                ..crate::runner::ProviderSpec::default()
            }),
            cloud: Some(meh_harness::Cloud {
                project: "acme".into(),
                location: "global".into(),
            }),
            as_it_is: false,
            on_plan: false,
            settings_from: Some(folder.join("settings")),
            who: Some(meh_proto::profile::Account::on_device("acme")),
            kept_in: Some(folder.join("kept-in")),
            env: [("ACME_ENV".to_owned(), "yes".to_owned())].into(),
        };
        agents.set_profile(profile, small, real.clone());
        let place = SessionPlace {
            agent: small,
            folder: kept,
        };
        let gone = agents
            .forget_at(profile, Some(&place), &[OWN_SESSION.to_owned()])
            .await
            .unwrap();
        assert_eq!(gone, [OWN_SESSION]);
        assert!(!file.exists());
        assert_eq!(setup.seen.lock().unwrap().clone(), Some(real));
    }

    #[tokio::test]
    async fn a_signed_out_profile_is_not_asked_for_its_limits() {
        let folder = meh_testing::TestDir::new();
        let agents = simple_agents(Arc::new(DummySetup { shell_error: None }));
        let profile = ProfileId::made_at(1);
        let sign_in = SignInSpec {
            home: Some(folder.join("antigravity/.gemini")),
            on_plan: true,
            ..SignInSpec::default()
        };
        agents.set_profile(profile, Harness::Antigravity, sign_in.clone());
        let asked = agents.limits(profile).await;
        assert!(asked.is_err(), "it looks for the program: {asked:?}");
        agents.expect_sign_in(profile, Harness::Antigravity, sign_in.clone());
        assert_eq!(agents.limits(profile).await, Ok(None));
        agents.set_profile(profile, Harness::Antigravity, sign_in);
        assert!(agents.limits(profile).await.is_err());
    }

    #[tokio::test]
    async fn a_computers_own_sign_in_with_no_home_uses_its_account_folder() {
        let folder = meh_testing::TestDir::new();
        let own = folder.join("own-claude");
        let projects = own.join("projects/-home-dana-api");
        std::fs::create_dir_all(&projects).unwrap();
        let file = projects.join(format!("{OWN_SESSION}.jsonl"));
        std::fs::write(&file, "{}").unwrap();
        unsafe { std::env::set_var("CLAUDE_CONFIG_DIR", &own) };
        let agents = simple_agents(Arc::new(DummySetup { shell_error: None }));
        let profile = ProfileId::made_at(1);
        agents.set_profile(
            profile,
            Harness::ClaudeCode,
            SignInSpec {
                home: None,
                as_it_is: true,
                ..SignInSpec::default()
            },
        );
        let place = SessionPlace {
            agent: Harness::ClaudeCode,
            folder: folder.join("not-this-one"),
        };
        let gone = agents
            .forget_at(profile, Some(&place), &[OWN_SESSION.to_owned()])
            .await
            .unwrap();
        assert_eq!(gone, [OWN_SESSION]);
        assert!(!file.exists());
    }
}
