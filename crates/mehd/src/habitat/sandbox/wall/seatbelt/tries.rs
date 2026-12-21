use super::{Seatbelt, Started, block::PORTS, given::place, guard::PUTS_IT_BEHIND, names};
use crate::{
    habitat::sandbox::{
        room::Room,
        wall::{Behind, Listens, Wall as _},
    },
    processes::Environment,
    scratch::Scratch,
};
use meh_proto::id::ThreadId;
use std::{
    fs,
    net::{Ipv4Addr, TcpListener},
    process::Stdio,
    time::Duration,
};
use tokio::{process::Command, time::timeout};

const WITHIN: Duration = Duration::from_secs(20);
const LAUNCHD: &str = "/bin/launchctl";
const SHELL: &str = "/bin/bash";
const BECOMES_IT: &str = r#"exec "$0" "$@""#;

fn say(error: impl ToString) -> String {
    error.to_string()
}

impl Seatbelt {
    pub(super) async fn tries_to_get_out(&self) -> Result<(), String> {
        let scratch = Scratch::new().map_err(say)?;
        let folder = scratch.canonicalize().map_err(say)?;
        let room = Room::of(&folder, ThreadId::made_at(0));
        room.make().map_err(say)?;
        let (work, hidden) = (folder.join("work"), folder.join("hidden"));
        fs::create_dir_all(&work).map_err(say)?;
        fs::write(&hidden, "hidden").map_err(say)?;
        let door = self.opens(&room).map_err(say)?;
        let Listens::OnAPort(_door) = door.listens else {
            return Err("a sandbox on a Mac needs a port as its door".to_owned());
        };
        let outside = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(say)?;
        let outside = (outside.local_addr().map_err(say)?.port(), outside);

        let behind = Behind {
            room,
            work,
            reads: vec![],
            writes: vec![],
            port: None,
            environment: Environment::from([("PATH".to_owned(), "/usr/bin:/bin".to_owned())]),
        };
        let started = self.starts(&behind).await?;
        let Started {
            guarded,
            environment,
            ..
        } = &started;
        let program = behind.room.given().join("tries");
        place(&program, meh_mac_room::TRIES_TO_GET_OUT, 0o755).map_err(say)?;
        let job = format!("{}.job", guarded.name);
        let mut tries = Command::new(PUTS_IT_BEHIND);
        tries
            .arg("-f")
            .arg(guarded.profile())
            .args([SHELL, "-c", BECOMES_IT])
            .args([&program, &hidden, &folder.join("planted")])
            .arg(behind.work.join("own"))
            .arg(&job)
            .args([outside.0, door.port, guarded.block, PORTS].map(|it| it.to_string()))
            .arg(std::process::id().to_string())
            .arg(&self.home)
            .env_clear()
            .envs(environment)
            .current_dir(&behind.work)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        let said = timeout(WITHIN, tries.output()).await;
        let left = names::who_knows(&guarded.name)?;
        let ended = started.ends().await;
        ended?;
        let said = said.map_err(|_| "a sandbox doesn't answer")?.map_err(say)?;
        if !said.status.success() {
            take_back(&job).await;
            let [what, why] = [&said.stdout, &said.stderr].map(|it| String::from_utf8_lossy(it));
            let what = [what.trim(), why.trim()].join(" ");
            return Err(format!(
                "macOS doesn't keep a sandbox shut: it {}",
                what.trim()
            ));
        }
        match left.is_empty() {
            true => Err("meh can't find what runs in a sandbox".to_owned()),
            false => Ok(()),
        }
    }
}

async fn take_back(job: &str) {
    let mut removes = Command::new(LAUNCHD);
    removes.args(["remove", job]).stderr(Stdio::null());
    let _ = removes.status().await;
}
