use super::{
    SandboxInstance,
    egress_proxy::{EgressProxy, ProxyKeys},
    isolation::{
        IsolationBackend, LaunchCommand, SandboxSpec, host_toolchain_dirs, rustup_home_env,
    },
    layout::SandboxLayout,
    local_provider::SandboxContext,
    port_forward::PortForwarder,
};
use crate::{
    adapter::{Reply, sessions::copy_all},
    habitat::worktree::delete,
    harness::{model_service::GetsToItsModels, on_device},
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
use meh_daemon_common::{home::Home, internet::Internet};
use meh_proto::id::ThreadId;
use std::{
    fs, io,
    os::unix::{fs::PermissionsExt, net::UnixListener},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const LOOPBACK_IP: &str = "127.0.0.1";
const DEFAULT_PATH: &str = "/usr/local/bin:/usr/bin:/bin";
const DEFAULT_LANG: &str = "C.UTF-8";
const DIR_MODE_PRIVATE: u32 = 0o700;

pub struct SandboxRuntimeConfig {
    pub home: Home,
    pub user_home: PathBuf,
    pub program: PathBuf,
    pub agents: Vec<PathBuf>,
    pub isolation: Arc<dyn IsolationBackend>,
    pub context: Arc<dyn SandboxContext>,
    pub internet: Internet,
}

struct SandboxNetwork {
    proxy: EgressProxy,
    port: u16,
    relay_socket: Option<PathBuf>,
    preview_host: Option<&'static str>,
    _forwarder: Option<PortForwarder>,
}

pub struct SandboxLauncher {
    config: Arc<SandboxRuntimeConfig>,
    thread: ThreadId,
    layout: SandboxLayout,
    store: PathBuf,
    work: PathBuf,
    network: Mutex<Option<Arc<SandboxNetwork>>>,
}

fn err_string(error: io::Error) -> String {
    error.to_string()
}

struct SandboxSignIn {
    folder: PathBuf,
    file: String,
    env_var: Option<&'static str>,
}

impl SandboxLauncher {
    pub fn new(
        config: Arc<SandboxRuntimeConfig>,
        thread: ThreadId,
        instance: SandboxInstance,
        work: PathBuf,
    ) -> Self {
        Self {
            config,
            thread,
            layout: instance.layout,
            store: instance.store,
            work,
            network: Mutex::default(),
        }
    }

    fn open_network(&self) -> Result<Arc<SandboxNetwork>, String> {
        let mut slot = self.network.lock().unwrap();
        if let Some(network) = &*slot {
            return Ok(network.clone());
        }
        let context = &self.config.context;
        let config = context.proxy_config(self.thread)?;
        self.layout.create_dirs().map_err(err_string)?;
        let keys = ProxyKeys::load_or_create(&self.layout.keys_file()).map_err(err_string)?;
        let binding = self
            .config
            .isolation
            .bind_proxy(&self.layout)
            .map_err(err_string)?;
        let binds_it_itself = binding.forward_socket.is_none();
        let forwarder =
            binding
                .forward_socket
                .zip(config.dev_server_port)
                .and_then(|(at, port)| {
                    let opened = PortForwarder::bind(port, &at);
                    log_error("couldn't lead to what a sandbox serves", opened)
                });
        let internet = self.config.internet.clone();
        let proxy = EgressProxy::start(binding.listener, config, keys, context.clone(), internet);
        let network = Arc::new(SandboxNetwork {
            proxy,
            port: binding.port,
            relay_socket: binding.relay_socket,
            preview_host: match &forwarder {
                Some(_) => Some(LOOPBACK_IP),
                None => binds_it_itself.then_some(LOCALHOST),
            },
            _forwarder: forwarder,
        });
        *slot = Some(network.clone());
        Ok(network)
    }

    pub fn close_network(&self) {
        self.network.lock().unwrap().take();
    }

    fn sandbox_sign_in(&self, network: &SandboxNetwork) -> Result<Option<SandboxSignIn>, String> {
        let at_first = &network.proxy.config().models;
        if !matches!(at_first, GetsToItsModels::Itself { .. }) {
            return Ok(None);
        }
        let now = self.config.context.proxy_config(self.thread)?;
        let GetsToItsModels::Itself { file, told_in } = now.models else {
            return Ok(None);
        };
        let all = self.config.home.sign_ins_of_sandboxes();
        Ok(Some(SandboxSignIn {
            folder: all.join(now.profile.to_string()),
            file,
            env_var: told_in,
        }))
    }

    fn environment(&self, network: &SandboxNetwork) -> Environment {
        let own = |path: &Path| path.display().to_string();
        let path = search_path::latest().map_or_else(|| DEFAULT_PATH.to_owned(), |(_, path)| path);
        let path = self.rewrite_path(path);
        let mut all = network.proxy.environment(network.port);
        let its = [
            ("PATH", path),
            ("HOME", own(&self.layout.home_dir())),
            ("TMPDIR", own(&self.config.isolation.temp_dir(&self.layout))),
            ("XDG_CACHE_HOME", own(&self.layout.cache_dir())),
            ("LANG", DEFAULT_LANG.to_owned()),
        ];
        all.extend(its.map(|(name, value)| (name.to_owned(), value)));
        all.extend(rustup_home_env(&self.config.user_home));
        all
    }

    fn readonly_mount_paths(&self) -> Vec<PathBuf> {
        let config = &self.config;
        let files = config.home.files().of(self.thread);
        let mut reads = host_toolchain_dirs(&config.user_home);
        reads.extend([config.program.clone(), self.store.clone(), files]);
        reads.push(config.home.code_of_extensions());
        reads.extend(config.agents.iter().cloned());
        let user_home = config.user_home.canonicalize().ok();
        let meh_home = config.home.0.canonicalize().ok();
        let more = config.context.extension_read_paths(self.thread).into_iter();
        reads.extend(more.filter(|path| {
            !is_forbidden_extension_read_path(path, user_home.as_deref(), meh_home.as_deref())
        }));
        reads.retain(|path| path.exists());
        reads
    }

    fn sandbox_spec(&self, network: &SandboxNetwork) -> io::Result<SandboxSpec> {
        fs::create_dir_all(self.config.home.files().of(self.thread))?;
        let mut write_paths = vec![];
        if let Ok(Some(SandboxSignIn { folder, .. })) = self.sandbox_sign_in(network) {
            fs::create_dir_all(&folder)?;
            fs::set_permissions(&folder, fs::Permissions::from_mode(DIR_MODE_PRIVATE))?;
            write_paths.push(folder);
        }
        Ok(SandboxSpec {
            layout: self.layout.clone(),
            work_dir: self.work.clone(),
            read_paths: self.readonly_mount_paths(),
            write_paths,
            dev_port: network.proxy.config().dev_server_port,
            environment: self.environment(network),
        })
    }

    async fn launch_runner(&self, new: New<'_>) -> Result<u32, String> {
        let network = self.open_network()?;
        self.layout.create_dirs().map_err(err_string)?;
        self.layout.clear_cached_status().map_err(err_string)?;
        fs::create_dir_all(&self.work).map_err(err_string)?;
        let spec = self.sandbox_spec(&network).map_err(err_string)?;
        let listener = UnixListener::bind(&new.socket).map_err(err_string)?;
        let (isolation, program) = (&self.config.isolation, &self.config.program);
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
        if let Some(relay_socket) = &network.relay_socket {
            command.extend(["--door".into(), relay_socket.into()]);
        }
        let launch = LaunchCommand {
            command,
            listener_fd: listener.into(),
        };
        let spawned = isolation.spawn(&spec, launch).await?;
        let file = runner_pid_file(&self.layout.sockets_dir(), new.id);
        fs::write(file, spawned.supervisor_pid.to_string()).map_err(err_string)?;
        Ok(spawned.supervisor_pid)
    }

    fn stage_skills(&self, packs: &[PathBuf]) -> io::Result<Vec<PathBuf>> {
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

    fn stage_models_file(&self, models_file: Option<PathBuf>) -> io::Result<Option<PathBuf>> {
        let Some(known) = models_file else {
            return Ok(None);
        };
        let to = self.layout.models_file();
        fs::copy(known, &to)?;
        Ok(Some(to))
    }

    fn configure_session(&self, mut spec: StartSession) -> Result<StartSession, String> {
        let network = self.open_network()?;
        spec.path = spec.path.map(|path| self.rewrite_path(path));
        spec.commands = None;
        spec.skills = self.stage_skills(&spec.skills).map_err(err_string)?;
        let models = self
            .stage_models_file(spec.models_file.take())
            .map_err(err_string)?;
        let headers = spec.sign_in.provider.as_ref();
        let headers = headers.map(|its| its.headers.clone()).unwrap_or_default();
        spec.told = network.proxy.model_config(models.as_deref(), &headers);
        let own = self.sandbox_sign_in(&network)?;
        if let Some((name, own)) = own.as_ref().and_then(|own| Some((own.env_var?, own))) {
            let folder = own.folder.display().to_string();
            spec.told.environment.insert(name.to_owned(), folder);
        }
        let kept_in = own.and_then(|own| own.env_var.is_none().then_some(own.folder));
        if let Some(name) = on_device(spec.harness).temporary_variable() {
            let folder = self.config.isolation.temp_dir(&self.layout);
            let folder = folder.display().to_string();
            spec.told.environment.insert(name.to_owned(), folder);
        }
        if let Some(adapter) = &mut spec.adapter {
            adapter.keeps_in = self.layout.agent_dir();
            adapter.in_a_sandbox = true;
        }
        let has_a_key = spec.sign_in.api_key.is_some();
        let provider = spec.sign_in.provider.map(|its| ProviderSpec {
            api: network.proxy.models_base_url().unwrap_or_default(),
            key: network.proxy.placeholder().to_owned(),
            apis: network.proxy.rewrite_provider_apis(&its.apis),
            ..its
        });
        spec.sign_in = SignInSpec {
            home: Some(self.layout.agent_dir()),
            api_key: has_a_key.then(|| network.proxy.placeholder().to_owned()),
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

impl Starts for SandboxLauncher {
    fn start<'a>(&'a self, new: New<'a>) -> Reply<'a, u32> {
        Box::pin(self.launch_runner(new))
    }

    fn pid_of(&self, id: &str, _said: u32, _peer: Option<u32>) -> Option<u32> {
        let file = runner_pid_file(&self.layout.sockets_dir(), id);
        fs::read_to_string(file).ok()?.trim().parse().ok()
    }

    fn runner_behind(&self, first: u32) -> u32 {
        self.config.isolation.runner_or_supervisor_pid(first)
    }

    fn is_for_one(&self) -> bool {
        true
    }

    fn clears(&self) -> Reply<'_, ()> {
        Box::pin(async {
            self.config.isolation.terminate(&self.layout).await?;
            self.close_network();
            delete(&self.layout.sockets_dir()).map_err(err_string)
        })
    }
}

impl SandboxHandle for SandboxLauncher {
    fn socket_dir(&self) -> PathBuf {
        self.layout.sockets_dir()
    }

    fn ensure_proxy_open(&self) -> Result<(), String> {
        self.open_network().map(drop)
    }

    fn preview_host(&self) -> Option<&'static str> {
        self.network.lock().unwrap().as_ref()?.preview_host
    }

    fn probe_local_port(&self, port: u16) -> Result<bool, String> {
        self.config
            .isolation
            .probe_local_port(&self.layout, port)
            .map_err(err_string)
    }

    fn rewrite_path(&self, given: String) -> String {
        self.config
            .isolation
            .rewrite_path(&self.layout, &self.readonly_mount_paths(), given)
    }

    fn passes_sign_in_precheck(&self) -> bool {
        let Ok(network) = self.open_network() else {
            return true;
        };
        let Ok(Some(own)) = self.sandbox_sign_in(&network) else {
            return true;
        };
        let kept = own.folder.join(own.file).symlink_metadata();
        kept.is_ok_and(|kept| kept.is_file())
    }

    fn prepare_session(self: Arc<Self>, spec: StartSession) -> Reply<'static, StartSession> {
        Box::pin(async move {
            let fits = meh_telemetry::blocking(move || self.configure_session(spec)).await;
            fits.map_err(|error| error.to_string())?
        })
    }
}

const FORBIDDEN_READ_ROOTS: [&str; 5] = ["/etc", "/private/etc", "/proc", "/sys", "/boot"];

fn is_forbidden_device_path(path: &Path) -> bool {
    if !path.starts_with("/dev") {
        return false;
    }
    !(path.starts_with("/dev/shm") && path != Path::new("/dev/shm"))
}

fn is_forbidden_extension_read_path(
    path: &Path,
    user_home: Option<&Path>,
    meh_home: Option<&Path>,
) -> bool {
    let Ok(really) = path.canonicalize() else {
        return true;
    };
    if let Some(meh) = meh_home
        && (meh.starts_with(&really) || really.starts_with(meh))
    {
        return true;
    }
    if let Some(home) = user_home {
        if home.starts_with(&really) {
            return true;
        }
        if let Ok(rel) = really.strip_prefix(home) {
            let first = rel
                .components()
                .next()
                .and_then(|part| part.as_os_str().to_str());
            if first.is_some_and(|name| name.starts_with('.') && name != ".local") {
                return true;
            }
        }
    }
    is_forbidden_device_path(&really)
        || FORBIDDEN_READ_ROOTS
            .iter()
            .any(|root| really.starts_with(Path::new(root)))
}

#[cfg(test)]
mod extension_read_tests {
    use super::*;

    #[test]
    fn forbidden_extension_read_paths_block_home_secrets_and_meh_home() {
        let root = meh_testing::TestDir::new();
        let home = root.join("home");
        let meh = home.join(".meh");
        let ssh = home.join(".ssh");
        let local_tool = home.join(".local/share/tool");
        let app_dir = root.join("opt/tool");
        for dir in [&meh, &ssh, &local_tool, &app_dir] {
            fs::create_dir_all(dir).unwrap();
        }
        let home_c = home.canonicalize().unwrap();
        let meh_c = meh.canonicalize().unwrap();
        let blocked =
            |path: &Path| is_forbidden_extension_read_path(path, Some(&home_c), Some(&meh_c));
        assert!(blocked(&root));
        assert!(blocked(&home));
        assert!(blocked(&meh));
        assert!(blocked(&ssh));
        assert!(!blocked(&local_tool));
        assert!(!blocked(&app_dir));
    }
}
