mod block;
mod certificates;
mod given;
pub mod guard;
mod kept;
mod names;
mod of_apple;
mod profile;
mod tries;

use super::{Behind, Raised, Runs, Wall, WayOut};
use crate::{
    adapter::Reply,
    habitat::sandbox::{egress_proxy::ProxyListener, layout::SandboxLayout},
    ports::takes_connections,
    processes::Environment,
};
use block::Block;
use guard::Guarded;
use kept::Kept;
use meh_link::habitat::WhyNot;
use of_apple::Apple;
use std::{
    fs, io,
    path::PathBuf,
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    net::TcpListener,
    process::{Child, Command},
    time::sleep,
};

const WITHIN: Duration = Duration::from_secs(10);
const BETWEEN_LOOKS: Duration = Duration::from_millis(3);
const HAS_NO_DOOR: &str = "a sandbox has no door yet";
pub const GUARDS: &str = "guard";
const WITHOUT_THE_KEYCHAIN: &str = "(version 1)(allow default)(deny mach-lookup \
(global-name \"com.apple.SecurityServer\") (global-name \"com.apple.securityd.xpc\") \
(global-name \"com.apple.security.agent\") (global-name \"com.apple.authd\"))";

pub fn away_from_the_keychain(command: Vec<String>) -> Vec<String> {
    let behind = [guard::PUTS_IT_BEHIND, "-p", WITHOUT_THE_KEYCHAIN];
    behind
        .map(str::to_owned)
        .into_iter()
        .chain(command)
        .collect()
}

pub struct Seatbelt {
    pub home: PathBuf,
}

struct Started {
    guarded: Guarded,
    file: PathBuf,
    environment: Environment,
    held: Block,
}

fn say(error: impl ToString) -> String {
    error.to_string()
}

async fn aside<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    meh_telemetry::blocking(work).await.map_err(say)?
}

impl Started {
    async fn ends(self) -> Result<(), String> {
        aside(move || self.guarded.ends()).await
    }

    async fn is_up(&self, guard: &mut Child) -> bool {
        let began = Instant::now();
        while began.elapsed() < WITHIN {
            if names::who_knows(&self.guarded.name).is_ok_and(|all| !all.is_empty()) {
                return true;
            }
            if !matches!(guard.try_wait(), Ok(None)) {
                return false;
            }
            sleep(BETWEEN_LOOKS).await;
        }
        false
    }
}

impl Seatbelt {
    async fn starts(&self, behind: &Behind) -> Result<Started, String> {
        let layout = &behind.room;
        let kept = Kept::of(layout).map_err(say)?.ok_or(HAS_NO_DOOR)?;
        let held = aside(Block::take).await?;
        let name = format!("{}.{:08x}", kept.name, rand::random::<u32>());
        let apple = Apple::here();
        let roots = certificates::that_macos_trusts().await;
        let environment = given::give(behind, &name, held.first, &apple, roots).map_err(say)?;
        let links = match &apple.folders {
            Some(folders) => {
                let cache = layout.cache_dir().join("of-macos");
                folders.lead_into(&name, &layout.tmp_dir(), &cache)
            }
            None => Ok(vec![]),
        };
        let profile = profile::of(
            behind,
            &profile::Its {
                names: &[kept.name.clone(), name.clone(), block::name_of(held.first)],
                door: kept.door,
                block: held.first,
                dev_server: behind.port,
                links: &links.map_err(say)?,
            },
            &apple,
        );
        let guarded = Guarded::new(name, &kept, layout, apple.folders, held.first);
        Ok(Started {
            file: guarded.keep(&profile).map_err(say)?,
            guarded,
            environment,
            held,
        })
    }

    async fn raises(&self, behind: &Behind, runs: Runs) -> Result<Raised, String> {
        let started = self.starts(behind).await?;
        let complaints = behind.room.stderr_log();
        let program = runs.command.first().ok_or("a sandbox runs nothing")?;
        let mut command = Command::new(program);
        command
            .arg(GUARDS)
            .arg(&started.file)
            .args(&runs.command)
            .env_clear()
            .envs(&started.environment)
            .current_dir(&behind.work)
            .stdin(Stdio::from(runs.listens_on))
            .stdout(Stdio::null())
            .stderr(fs::File::create(&complaints).map_err(say)?)
            .process_group(0);
        let spawned = command.spawn();
        drop(command);
        let mut guard = match spawned {
            Ok(guard) => guard,
            Err(error) => {
                started.ends().await?;
                return Err(format!("couldn't start a sandbox: {error}"));
            }
        };
        if started.is_up(&mut guard).await {
            drop(started.held);
            let pid = guard.id().unwrap_or_default();
            return Ok(Raised {
                starter: pid,
                first: pid,
            });
        }
        let _ = guard.kill().await;
        started.ends().await?;
        let why = fs::read_to_string(&complaints).unwrap_or_default();
        Err(format!("the sandbox didn't start: {}", why.trim()))
    }
}

impl Wall for Seatbelt {
    fn first_part(&self) -> &'static str {
        "--on-stdin"
    }

    fn check(&self) -> Reply<'_, (), WhyNot> {
        Box::pin(async { Ok(self.tries_to_get_out().await?) })
    }

    fn opens(&self, layout: &SandboxLayout) -> io::Result<WayOut> {
        let (kept, listener) = Kept::open(layout)?;
        listener.set_nonblocking(true)?;
        Ok(WayOut {
            listens: ProxyListener::Tcp(TcpListener::from_std(listener)?),
            port: kept.door,
            relays_to: None,
            dialled_at: None,
        })
    }

    fn path(&self, layout: &SandboxLayout, reads: &[PathBuf], given: String) -> String {
        given::path(layout, reads, &given, &Apple::here())
    }

    fn temporary(&self, layout: &SandboxLayout) -> PathBuf {
        layout.tmp_dir()
    }

    fn raise<'a>(&'a self, behind: &'a Behind, runs: Runs) -> Reply<'a, Raised> {
        Box::pin(self.raises(behind, runs))
    }

    fn serves(&self, _: &SandboxLayout, port: u16) -> io::Result<bool> {
        Ok(takes_connections(port))
    }

    fn ends<'a>(&'a self, layout: &'a SandboxLayout) -> Reply<'a, ()> {
        Box::pin(async move {
            let left = Guarded::left_in(layout);
            aside(move || left.iter().try_for_each(Guarded::ends)).await
        })
    }
}
