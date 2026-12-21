use super::{block::PORTS, of_apple::Apple};
use crate::{
    habitat::sandbox::{room::Room, wall::Behind},
    harness::on_device,
    processes::Environment,
    search_path::all_in,
};
use meh_proto::profile::Harness;
use std::{
    env::{join_paths, split_paths},
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

const LIBRARY: &str = "ports.dylib";
const LOADS: &str = "DYLD_INSERT_LIBRARIES";
const SHIMMED_BY_APPLE: &str = "/usr/bin";
const DROPPED_BY_A_SHELL: [&str; 8] = [
    "bun", "cargo", "deno", "node", "npm", "python", "python3", "uv",
];
const SHELL_READS: [&str; 2] = [".zshrc", ".zprofile"];
const NOHUP_WITHOUT_LAUNCHD: &str = r#"trap '' HUP
[ ! -t 1 ] || exec >> nohup.out
[ ! -t 2 ] || exec 2>&1
exec "$@"
"#;

fn programs(room: &Room) -> PathBuf {
    room.on_a_mac().join("bin")
}

pub fn place(file: &Path, content: &[u8], mode: u32) -> io::Result<()> {
    let new = file.with_extension("new");
    fs::write(&new, content)?;
    fs::set_permissions(&new, fs::Permissions::from_mode(mode))?;
    fs::rename(new, file)
}

fn for_a_shell(path: &Path) -> io::Result<String> {
    let path = path.to_str().ok_or(io::ErrorKind::InvalidFilename)?;
    let quoted = shlex::try_quote(path).map_err(io::Error::other)?;
    Ok(quoted.into_owned())
}

pub fn path(room: &Room, given: &str, apple: &Apple) -> String {
    let first = programs(room);
    let mut all = vec![first];
    for folder in split_paths(given) {
        let before = match folder == Path::new(SHIMMED_BY_APPLE) {
            true => apple.programs(),
            false => vec![],
        };
        for folder in before.into_iter().chain([folder]) {
            if !all.contains(&folder) {
                all.push(folder);
            }
        }
    }
    let joined = join_paths(all).ok().and_then(|all| all.into_string().ok());
    joined.unwrap_or_else(|| given.to_owned())
}

fn wrap(room: &Room, path: &str, loads: &str) -> io::Result<()> {
    let own = programs(room);
    fs::create_dir_all(&own)?;
    for name in DROPPED_BY_A_SHELL {
        let mut found = all_in(path, name).filter(|found| !found.starts_with(&own));
        match found.next() {
            Some(program) => {
                let runs = for_a_shell(&program)?;
                let script = format!("#!/bin/sh\n{loads}exec {runs} \"$@\"\n");
                place(&own.join(name), script.as_bytes(), 0o755)?;
            }
            None => crate::private::remove(&own.join(name))?,
        }
    }
    let nohup = format!("#!/bin/sh\n{loads}{NOHUP_WITHOUT_LAUNCHD}");
    place(&own.join("nohup"), nohup.as_bytes(), 0o755)
}

pub fn give(behind: &Behind, name: &str, block: u16, apple: &Apple) -> io::Result<Environment> {
    let room = &behind.room;
    let own = room.on_a_mac();
    fs::create_dir_all(&own)?;
    let library = own.join(LIBRARY);
    place(&library, meh_mac_room::PORTS_FROM_THE_BLOCK, 0o755)?;
    let loads = format!("export {LOADS}={}\n", for_a_shell(&library)?);
    let mut environment = behind.environment.clone();
    let path = environment.get("PATH").cloned().unwrap_or_default();
    wrap(room, &path, &loads)?;
    let bash = own.join("bash");
    place(&bash, loads.as_bytes(), 0o644)?;
    let zsh = format!("{loads}[ ! -r ~/.zshenv ] || . ~/.zshenv\n");
    place(&own.join(".zshenv"), zsh.as_bytes(), 0o644)?;
    for file in SHELL_READS {
        let reads = format!("[ ! -r ~/{file} ] || . ~/{file}\n");
        place(&own.join(file), reads.as_bytes(), 0o644)?;
    }

    let text = |path: &Path| path.display().to_string();
    let turn = room.inside().join("next-port");
    let its = [
        ("BASH_ENV", text(&bash)),
        ("ZDOTDIR", text(&own)),
        ("MEH_PORTS", format!("{block}+{PORTS}:{}", turn.display())),
        ("DIRHELPER_USER_DIR_SUFFIX", name.to_owned()),
        ("GIT_CONFIG_NOSYSTEM", "1".to_owned()),
    ];
    environment.extend(its.map(|(name, value)| (name.to_owned(), value)));
    let agents = Harness::ALL.into_iter();
    let agents = agents.filter_map(|of| on_device(of).temporary_variable());
    environment.extend(agents.map(|name| (name.to_owned(), text(&room.temporary()))));
    let developer = [
        ("DEVELOPER_DIR", apple.developer.clone()),
        ("SDKROOT", apple.headers()),
    ];
    for (name, path) in developer {
        environment.extend(path.map(|path| (name.to_owned(), text(&path))));
    }
    Ok(environment)
}
