use super::{
    block::PORTS,
    of_apple::{Apple, TOOLS, UserFolders},
    profile::of_everyone,
};
use crate::{
    habitat::sandbox::{layout::SandboxLayout, wall::Behind},
    ports::{BLOCK, Block},
    processes::Environment,
    search_path::all_in,
};
use std::{
    env::{join_paths, split_paths},
    fs, io,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

const LIBRARY: &str = "ports.dylib";
const LOADS: &str = "DYLD_INSERT_LIBRARIES";
const SHIMMED_BY_APPLE: &str = "/usr/bin";
const DROPPED_BY_A_SHELL: [&str; 8] = [
    "bun", "cargo", "deno", "node", "npm", "python", "python3", "uv",
];
const FOLDERS_OF_ITS_OWN: &str = "DIRHELPER_USER_DIR_SUFFIX";
const READ_ROOTS_FROM: [&str; 3] = ["SSL_CERT_FILE", "GIT_SSL_CAINFO", "CARGO_HTTP_CAINFO"];
const SWIFT: &str = "swiftc";
const WITHOUT_ITS_OWN_SANDBOX: &str = "-disable-sandbox";
const WHO_IT_IS: [&str; 2] = ["LOGNAME", "USER"];
const SHELL_READS: [&str; 2] = [".zshrc", ".zprofile"];
const NOHUP_WITHOUT_LAUNCHD: &str = r#"trap '' HUP
[ ! -t 1 ] || exec >> nohup.out
[ ! -t 2 ] || exec 2>&1
exec "$@"
"#;

fn programs(layout: &SandboxLayout) -> PathBuf {
    layout.macos_dir().join("bin")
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

pub fn path(layout: &SandboxLayout, reads: &[PathBuf], given: &str, apple: &Apple) -> String {
    let reads = reads.iter().cloned().chain(of_everyone(apple));
    let reads: Vec<_> = reads.filter_map(|path| path.canonicalize().ok()).collect();
    let may_read = |folder: &PathBuf| {
        let really = folder.canonicalize();
        really.is_ok_and(|really| reads.iter().any(|path| really.starts_with(path)))
    };
    let first = programs(layout);
    let mut all = vec![first];
    for folder in split_paths(given).filter(may_read) {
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

fn wrap(layout: &SandboxLayout, path: &str, loads: &str) -> io::Result<()> {
    let own = programs(layout);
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

fn finds_tools(layout: &SandboxLayout, folders: &UserFolders) -> io::Result<PathBuf> {
    let cache = layout.cache_dir();
    if !cache.symlink_metadata()?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    let own = cache.join(TOOLS);
    crate::private::remove(&own)?;
    if let Ok(mut known) = fs::File::open(folders.temporary.join(TOOLS)) {
        let mut to = fs::File::options();
        let mut to = to.write(true).create_new(true).mode(0o600).open(&own)?;
        io::copy(&mut known, &mut to)?;
    }
    Ok(own)
}

fn builds_with_xcode(
    layout: &SandboxLayout,
    name: &str,
    path: &str,
) -> io::Result<Option<PathBuf>> {
    let own = programs(layout);
    let mut found = all_in(path, SWIFT).filter(|found| !found.starts_with(&own));
    let Some(swift) = found.next() else {
        return Ok(None);
    };
    let (swift, temporary) = (for_a_shell(&swift)?, for_a_shell(&layout.tmp_dir())?);
    let script = format!(
        "#!/bin/sh\nexport TMPDIR={temporary} {FOLDERS_OF_ITS_OWN}={name}\nexec {swift} {WITHOUT_ITS_OWN_SANDBOX} \"$@\"\n"
    );
    let wrapped = own.join(SWIFT);
    place(&wrapped, script.as_bytes(), 0o755)?;
    let settings = layout.macos_dir().join("room.xcconfig");
    let says = format!(
        "OTHER_SWIFT_FLAGS = $(inherited) {WITHOUT_ITS_OWN_SANDBOX}\n\
         ENABLE_USER_SCRIPT_SANDBOXING = NO\n\
         SWIFT_EXEC = {}\n",
        wrapped.display()
    );
    place(&settings, says.as_bytes(), 0o644)?;
    Ok(Some(settings))
}

pub fn give(
    behind: &Behind,
    name: &str,
    block: u16,
    apple: &Apple,
    roots: Option<&str>,
) -> io::Result<Environment> {
    let layout = &behind.room;
    let own = layout.macos_dir();
    fs::create_dir_all(&own)?;
    let library = own.join(LIBRARY);
    place(&library, meh_mac_room::PORTS_FROM_THE_BLOCK, 0o755)?;
    let loads = format!("export {LOADS}={}\n", for_a_shell(&library)?);
    let mut environment = behind.environment.clone();
    let path = environment.get("PATH").cloned().unwrap_or_default();
    wrap(layout, &path, &loads)?;
    let bash = own.join("bash");
    place(&bash, loads.as_bytes(), 0o644)?;
    let zsh = format!("{loads}[ ! -r ~/.zshenv ] || . ~/.zshenv\n");
    place(&own.join(".zshenv"), zsh.as_bytes(), 0o644)?;
    for file in SHELL_READS {
        let reads = format!("[ ! -r ~/{file} ] || . ~/{file}\n");
        place(&own.join(file), reads.as_bytes(), 0o644)?;
    }

    let text = |path: &Path| path.display().to_string();
    let turn = layout.inside_dir().join("next-port");
    let its = [
        ("BASH_ENV", text(&bash)),
        ("ZDOTDIR", text(&own)),
        (BLOCK, Block::new(block, PORTS).said(&turn)),
        (FOLDERS_OF_ITS_OWN, name.to_owned()),
        ("GIT_CONFIG_NOSYSTEM", "1".to_owned()),
    ];
    environment.extend(its.map(|(name, value)| (name.to_owned(), value)));
    let who = WHO_IT_IS.map(|name| (name.to_owned(), std::env::var(name)));
    environment.extend(
        who.into_iter()
            .filter_map(|(name, is)| Some((name, is.ok()?))),
    );
    if let Some(roots) = roots {
        let file = own.join("roots.pem");
        place(&file, roots.as_bytes(), 0o644)?;
        environment.extend(READ_ROOTS_FROM.map(|name| (name.to_owned(), text(&file))));
    }
    let settings = builds_with_xcode(layout, name, &path)?;
    let tools = apple.folders.as_ref();
    let tools = tools.and_then(|folders| finds_tools(layout, folders).ok());
    let developer = [
        (TOOLS, tools),
        ("XCODE_XCCONFIG_FILE", settings),
        ("DEVELOPER_DIR", apple.developer.clone()),
        ("SDKROOT", apple.headers()),
    ];
    for (name, path) in developer {
        environment.extend(path.map(|path| (name.to_owned(), text(&path))));
    }
    Ok(environment)
}
