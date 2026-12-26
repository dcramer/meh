use super::{
    SandboxInstance,
    egress_proxy::{EgressProxy, ProxyKeys},
    isolation::{
        IsolationBackend, LaunchCommand, SandboxSpec, host_toolchain_dirs, rustup_home_env,
    },
    layout::SandboxLayout,
    on_device::Landlord,
    port_forward::PortForwarder,
};
use crate::{
    adapter::{Reply, sessions::copy_all},
    habitat::worktree::delete,
    harness::{model_service::GetsToItsModels, on_device},
    home::Home,
    internet::Internet,
    log_error,
    processes::Environment,
    runner::{
        LOCALHOST, ProviderSpec, SignInSpec, StartSession,
        multi_runtime::SandboxHandle,
        server::runner_pid_file,
        starting::{New, Starts},
    },
    search_path,
};
use meh_proto::id::ThreadId;
use std::{
    fs, io,
    os::unix::{fs::PermissionsExt, net::UnixListener},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const ONLY_THIS_ONE: &str = "127.0.0.1";
const PLAIN_PATH: &str = "/usr/local/bin:/usr/bin:/bin";
const LANGUAGE: &str = "C.UTF-8";
const ONLY_YOU: u32 = 0o700;

pub struct Grounds {
    pub home: Home,
    pub person: PathBuf,
    pub program: PathBuf,
    pub agents: Vec<PathBuf>,
    pub isolation: Arc<dyn IsolationBackend>,
    pub landlord: Arc<dyn Landlord>,
    pub internet: Internet,
}

struct Opened {
    proxy: EgressProxy,
    port: u16,
    relays_to: Option<PathBuf>,
    leads_in: Option<&'static str>,
    _forwarder: Option<PortForwarder>,
}

pub struct InRoom {
    grounds: Arc<Grounds>,
    thread: ThreadId,
    layout: SandboxLayout,
    store: PathBuf,
    work: PathBuf,
    opened: Mutex<Option<Arc<Opened>>>,
}

fn said(error: io::Error) -> String {
    error.to_string()
}

struct OwnSignIn {
    folder: PathBuf,
    file: String,
    told_in: Option<&'static str>,
}

impl InRoom {
    pub fn new(
        grounds: Arc<Grounds>,
        thread: ThreadId,
        instance: SandboxInstance,
        work: PathBuf,
    ) -> Self {
        Self {
            grounds,
            thread,
            layout: instance.room,
            store: instance.store,
            work,
            opened: Mutex::default(),
        }
    }

    fn door(&self) -> Result<Arc<Opened>, String> {
        let mut opened = self.opened.lock().unwrap();
        if let Some(opened) = &*opened {
            return Ok(opened.clone());
        }
        let landlord = &self.grounds.landlord;
        let config = landlord.proxy_config(self.thread)?;
        self.layout.create_dirs().map_err(said)?;
        let keys = ProxyKeys::load_or_create(&self.layout.keys_file()).map_err(said)?;
        let binding = self
            .grounds
            .isolation
            .bind_proxy(&self.layout)
            .map_err(said)?;
        let binds_it_itself = binding.forward_socket.is_none();
        let forwarder =
            binding
                .forward_socket
                .zip(config.dev_server_port)
                .and_then(|(at, port)| {
                    let opened = PortForwarder::bind(port, &at);
                    log_error("couldn't lead to what a sandbox serves", opened)
                });
        let internet = self.grounds.internet.clone();
        let proxy = EgressProxy::start(binding.listener, config, keys, landlord.clone(), internet);
        let its = Arc::new(Opened {
            proxy,
            port: binding.port,
            relays_to: binding.relay_socket,
            leads_in: match &forwarder {
                Some(_) => Some(ONLY_THIS_ONE),
                None => binds_it_itself.then_some(LOCALHOST),
            },
            _forwarder: forwarder,
        });
        *opened = Some(its.clone());
        Ok(its)
    }

    pub fn closes(&self) {
        self.opened.lock().unwrap().take();
    }

    fn own_sign_in(&self, opened: &Opened) -> Result<Option<OwnSignIn>, String> {
        let at_first = &opened.proxy.config().models;
        if !matches!(at_first, GetsToItsModels::Itself { .. }) {
            return Ok(None);
        }
        let now = self.grounds.landlord.proxy_config(self.thread)?;
        let GetsToItsModels::Itself { file, told_in } = now.models else {
            return Ok(None);
        };
        let all = self.grounds.home.sign_ins_of_sandboxes();
        Ok(Some(OwnSignIn {
            folder: all.join(now.profile.to_string()),
            file,
            told_in,
        }))
    }

    fn environment(&self, opened: &Opened) -> Environment {
        let own = |path: &Path| path.display().to_string();
        let path = search_path::latest().map_or_else(|| PLAIN_PATH.to_owned(), |(_, path)| path);
        let path = self.rewrite_path(path);
        let mut all = opened.proxy.environment(opened.port);
        let its = [
            ("PATH", path),
            ("HOME", own(&self.layout.home_dir())),
            (
                "TMPDIR",
                own(&self.grounds.isolation.temp_dir(&self.layout)),
            ),
            ("XDG_CACHE_HOME", own(&self.layout.cache_dir())),
            ("LANG", LANGUAGE.to_owned()),
        ];
        all.extend(its.map(|(name, value)| (name.to_owned(), value)));
        all.extend(rustup_home_env(&self.grounds.person));
        all
    }

    fn reads(&self) -> Vec<PathBuf> {
        let grounds = &self.grounds;
        let files = grounds.home.files().of(self.thread);
        let mut reads = host_toolchain_dirs(&grounds.person);
        reads.extend([grounds.program.clone(), self.store.clone(), files]);
        reads.push(grounds.home.code_of_extensions());
        reads.extend(grounds.agents.iter().cloned());
        let holds_everything = |path: &PathBuf| {
            let really = path.canonicalize().unwrap_or_default();
            [&grounds.person, &grounds.home.0]
                .iter()
                .any(|it| it.canonicalize().is_ok_and(|it| it.starts_with(&really)))
        };
        let more = grounds.landlord.read_by_extensions().into_iter();
        reads.extend(more.filter(|path| !holds_everything(path)));
        reads.retain(|path| path.exists());
        reads
    }

    fn sandbox_spec(&self, opened: &Opened) -> io::Result<SandboxSpec> {
        fs::create_dir_all(self.grounds.home.files().of(self.thread))?;
        let mut write_paths = vec![];
        if let Ok(Some(OwnSignIn { folder, .. })) = self.own_sign_in(opened) {
            fs::create_dir_all(&folder)?;
            fs::set_permissions(&folder, fs::Permissions::from_mode(ONLY_YOU))?;
            write_paths.push(folder);
        }
        Ok(SandboxSpec {
            layout: self.layout.clone(),
            work_dir: self.work.clone(),
            read_paths: self.reads(),
            write_paths,
            dev_port: opened.proxy.config().dev_server_port,
            environment: self.environment(opened),
        })
    }

    async fn starts(&self, new: New<'_>) -> Result<u32, String> {
        let opened = self.door()?;
        self.layout.create_dirs().map_err(said)?;
        self.layout.clear_cached_status().map_err(said)?;
        fs::create_dir_all(&self.work).map_err(said)?;
        let spec = self.sandbox_spec(&opened).map_err(said)?;
        let listener = UnixListener::bind(&new.socket).map_err(said)?;
        let (isolation, program) = (&self.grounds.isolation, &self.grounds.program);
        let mut command = vec![
            program.clone().into(),
            "runner".into(),
            "--home".into(),
            self.layout.inside_dir().into(),
            "--id".into(),
            new.id.into(),
            "--program".into(),
            program.clone().into(),
            isolation.runner_mode_flag().into(),
        ];
        if let Some(door) = &opened.relays_to {
            command.extend(["--door".into(), door.into()]);
        }
        let launch = LaunchCommand {
            command,
            listener_fd: listener.into(),
        };
        let spawned = isolation.spawn(&spec, launch).await?;
        let file = runner_pid_file(&self.layout.sockets_dir(), new.id);
        fs::write(file, spawned.supervisor_pid.to_string()).map_err(said)?;
        Ok(spawned.supervisor_pid)
    }

    fn gives_skills(&self, packs: &[PathBuf]) -> io::Result<Vec<PathBuf>> {
        let given = self.layout.skills_dir();
        delete(&given)?;
        let mut all = vec![];
        for (at, pack) in packs.iter().enumerate() {
            let name = pack.file_name().unwrap_or_default();
            let to = given.join(at.to_string()).join(name);
            fs::create_dir_all(given.join(at.to_string()))?;
            copy_all(&pack.canonicalize()?, &to)?;
            all.push(to);
        }
        Ok(all)
    }

    fn gives_models(&self, spec: &StartSession) -> io::Result<Option<PathBuf>> {
        let its = on_device(spec.harness);
        let Some(known) = its.models_file(&spec.sign_in, spec.program.version) else {
            return Ok(None);
        };
        let to = self.layout.models_file();
        match fs::copy(known, &to) {
            Ok(_) => Ok(Some(to)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn fit_in(&self, mut spec: StartSession) -> Result<StartSession, String> {
        let opened = self.door()?;
        spec.path = spec.path.map(|path| self.rewrite_path(path));
        spec.commands = None;
        spec.skills = self.gives_skills(&spec.skills).map_err(said)?;
        let models = self.gives_models(&spec).map_err(said)?;
        let headers = spec.sign_in.provider.as_ref();
        let headers = headers.map(|its| its.headers.clone()).unwrap_or_default();
        spec.told = opened.proxy.model_config(models.as_deref(), &headers);
        let own = self.own_sign_in(&opened)?;
        if let Some((name, own)) = own.as_ref().and_then(|own| Some((own.told_in?, own))) {
            let folder = own.folder.display().to_string();
            spec.told.environment.insert(name.to_owned(), folder);
        }
        let kept_in = own.and_then(|own| own.told_in.is_none().then_some(own.folder));
        if let Some(name) = on_device(spec.harness).temporary_variable() {
            let folder = self.grounds.isolation.temp_dir(&self.layout);
            let folder = folder.display().to_string();
            spec.told.environment.insert(name.to_owned(), folder);
        }
        if let Some(adapter) = &mut spec.adapter {
            adapter.keeps_in = self.layout.agent_dir();
            adapter.in_a_sandbox = true;
        }
        let has_a_key = spec.sign_in.api_key.is_some();
        let provider = spec.sign_in.provider.map(|its| ProviderSpec {
            api: opened.proxy.models_base_url().unwrap_or_default(),
            key: opened.proxy.placeholder().to_owned(),
            apis: opened.proxy.rewrite_provider_apis(&its.apis),
            ..its
        });
        spec.sign_in = SignInSpec {
            home: Some(self.layout.agent_dir()),
            api_key: has_a_key.then(|| opened.proxy.placeholder().to_owned()),
            plan: spec.sign_in.plan,
            provider,
            cloud: None,
            as_it_is: false,
            on_plan: spec.sign_in.on_plan,
            settings_from: None,
            who: spec.sign_in.who.filter(|_| kept_in.is_some()),
            kept_in,
        };
        Ok(spec)
    }
}

impl Starts for InRoom {
    fn start<'a>(&'a self, new: New<'a>) -> Reply<'a, u32> {
        Box::pin(self.starts(new))
    }

    fn pid_of(&self, id: &str, _said: u32, _peer: Option<u32>) -> Option<u32> {
        let file = runner_pid_file(&self.layout.sockets_dir(), id);
        fs::read_to_string(file).ok()?.trim().parse().ok()
    }

    fn runner_behind(&self, first: u32) -> u32 {
        self.grounds.isolation.runner_or_supervisor_pid(first)
    }

    fn is_for_one(&self) -> bool {
        true
    }

    fn clears(&self) -> Reply<'_, ()> {
        Box::pin(async {
            self.grounds.isolation.terminate(&self.layout).await?;
            self.closes();
            delete(&self.layout.sockets_dir()).map_err(said)
        })
    }
}

impl SandboxHandle for InRoom {
    fn socket_dir(&self) -> PathBuf {
        self.layout.sockets_dir()
    }

    fn ensure_proxy_open(&self) -> Result<(), String> {
        self.door().map(drop)
    }

    fn preview_host(&self) -> Option<&'static str> {
        self.opened.lock().unwrap().as_ref()?.leads_in
    }

    fn is_port_listening(&self, port: u16) -> Result<bool, String> {
        self.grounds
            .isolation
            .is_port_listening(&self.layout, port)
            .map_err(said)
    }

    fn rewrite_path(&self, given: String) -> String {
        self.grounds
            .isolation
            .rewrite_path(&self.layout, &self.reads(), given)
    }

    fn passes_sign_in_precheck(&self) -> bool {
        let Ok(opened) = self.door() else {
            return true;
        };
        let Ok(Some(own)) = self.own_sign_in(&opened) else {
            return true;
        };
        let kept = own.folder.join(own.file).symlink_metadata();
        kept.is_ok_and(|kept| kept.is_file())
    }

    fn prepare_session(self: Arc<Self>, spec: StartSession) -> Reply<'static, StartSession> {
        Box::pin(async move {
            let fits = meh_telemetry::blocking(move || self.fit_in(spec)).await;
            fits.map_err(|error| error.to_string())?
        })
    }
}
