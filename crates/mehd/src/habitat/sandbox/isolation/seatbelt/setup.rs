use super::{
    macos_paths::{MacosPaths, UserFolders, XCRUN_DB_NAME},
    port_block::BLOCK_SIZE,
    profile::system_readable_paths,
};
use crate::{
    habitat::sandbox::{isolation::SandboxSpec, layout::SandboxLayout},
    processes::Environment,
    search_path::all_in,
};
use meh_daemon_common::ports::{BLOCK, Block};
use std::{
    env::{join_paths, split_paths},
    fs, io,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

const PORTS_DYLIB_NAME: &str = "ports.dylib";
const DYLD_INSERT_VAR: &str = "DYLD_INSERT_LIBRARIES";
const USR_BIN: &str = "/usr/bin";
const WRAPPED_RUNTIMES: [&str; 8] = [
    "bun", "cargo", "deno", "node", "npm", "python", "python3", "uv",
];
const DIRHELPER_SUFFIX_VAR: &str = "DIRHELPER_USER_DIR_SUFFIX";
const CA_CERT_ENV_VARS: [&str; 3] = ["SSL_CERT_FILE", "GIT_SSL_CAINFO", "CARGO_HTTP_CAINFO"];
const SWIFTC_BIN: &str = "swiftc";
const DISABLE_SANDBOX_FLAG: &str = "-disable-sandbox";
const USER_ENV_VARS: [&str; 2] = ["LOGNAME", "USER"];
const ZSH_RC_FILES: [&str; 2] = [".zshrc", ".zprofile"];
const NOHUP_WRAPPER_SCRIPT: &str = r#"trap '' HUP
[ ! -t 1 ] || exec >> nohup.out
[ ! -t 2 ] || exec 2>&1
exec "$@"
"#;

fn shims_dir(layout: &SandboxLayout) -> PathBuf {
    layout.macos_dir().join("bin")
}

pub fn write_atomic(file: &Path, content: &[u8], mode: u32) -> io::Result<()> {
    let tmp = file.with_extension("new");
    fs::write(&tmp, content)?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
    fs::rename(tmp, file)
}

fn shell_quote_path(path: &Path) -> io::Result<String> {
    let path = path.to_str().ok_or(io::ErrorKind::InvalidFilename)?;
    let quoted = shlex::try_quote(path).map_err(io::Error::other)?;
    Ok(quoted.into_owned())
}

pub fn rewrite_path(
    layout: &SandboxLayout,
    read_paths: &[PathBuf],
    path: &str,
    macos: &MacosPaths,
) -> String {
    let readable = read_paths
        .iter()
        .cloned()
        .chain(system_readable_paths(macos));
    let readable: Vec<_> = readable.filter_map(|dir| dir.canonicalize().ok()).collect();
    let is_readable = |dir: &PathBuf| {
        let canonical = dir.canonicalize();
        canonical.is_ok_and(|canonical| {
            readable
                .iter()
                .any(|allowed| canonical.starts_with(allowed))
        })
    };
    let first = shims_dir(layout);
    let mut dirs = vec![first];
    for dir in split_paths(path).filter(is_readable) {
        let before = match dir == Path::new(USR_BIN) {
            true => macos.toolchain_bin_dirs(),
            false => vec![],
        };
        for dir in before.into_iter().chain([dir]) {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    let joined = join_paths(dirs)
        .ok()
        .and_then(|dirs| dirs.into_string().ok());
    joined.unwrap_or_else(|| path.to_owned())
}

fn write_runtime_shims(layout: &SandboxLayout, path: &str, dyld_export: &str) -> io::Result<()> {
    let bin_dir = shims_dir(layout);
    fs::create_dir_all(&bin_dir)?;
    for name in WRAPPED_RUNTIMES {
        let mut found = all_in(path, name).filter(|found| !found.starts_with(&bin_dir));
        match found.next() {
            Some(program) => {
                let quoted = shell_quote_path(&program)?;
                let script = format!("#!/bin/sh\n{dyld_export}exec {quoted} \"$@\"\n");
                write_atomic(&bin_dir.join(name), script.as_bytes(), 0o755)?;
            }
            None => meh_daemon_common::private::remove(&bin_dir.join(name))?,
        }
    }
    let nohup = format!("#!/bin/sh\n{dyld_export}{NOHUP_WRAPPER_SCRIPT}");
    write_atomic(&bin_dir.join("nohup"), nohup.as_bytes(), 0o755)
}

fn copy_xcrun_db(layout: &SandboxLayout, folders: &UserFolders) -> io::Result<PathBuf> {
    let cache_dir = layout.cache_dir();
    if !cache_dir.symlink_metadata()?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    let dest = cache_dir.join(XCRUN_DB_NAME);
    meh_daemon_common::private::remove(&dest)?;
    if let Ok(mut source) = fs::File::open(folders.temporary.join(XCRUN_DB_NAME)) {
        let mut options = fs::File::options();
        let mut out = options
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&dest)?;
        io::copy(&mut source, &mut out)?;
    }
    Ok(dest)
}

fn write_xcode_config(
    layout: &SandboxLayout,
    run_tag: &str,
    path: &str,
) -> io::Result<Option<PathBuf>> {
    let bin_dir = shims_dir(layout);
    let mut found = all_in(path, SWIFTC_BIN).filter(|found| !found.starts_with(&bin_dir));
    let Some(swiftc) = found.next() else {
        return Ok(None);
    };
    let (swiftc, tmp_dir) = (
        shell_quote_path(&swiftc)?,
        shell_quote_path(&layout.tmp_dir())?,
    );
    let script = format!(
        "#!/bin/sh\nexport TMPDIR={tmp_dir} {DIRHELPER_SUFFIX_VAR}={run_tag}\nexec {swiftc} {DISABLE_SANDBOX_FLAG} \"$@\"\n"
    );
    let wrapper = bin_dir.join(SWIFTC_BIN);
    write_atomic(&wrapper, script.as_bytes(), 0o755)?;
    let xcconfig = layout.macos_dir().join("room.xcconfig");
    let contents = format!(
        "OTHER_SWIFT_FLAGS = $(inherited) {DISABLE_SANDBOX_FLAG}\n\
         ENABLE_USER_SCRIPT_SANDBOXING = NO\n\
         SWIFT_EXEC = {}\n",
        wrapper.display()
    );
    write_atomic(&xcconfig, contents.as_bytes(), 0o644)?;
    Ok(Some(xcconfig))
}

pub fn prepare_environment(
    spec: &SandboxSpec,
    run_tag: &str,
    port_block_start: u16,
    macos: &MacosPaths,
    root_certs: Option<&str>,
) -> io::Result<Environment> {
    let layout = &spec.layout;
    let macos_dir = layout.macos_dir();
    fs::create_dir_all(&macos_dir)?;
    let dylib = macos_dir.join(PORTS_DYLIB_NAME);
    write_atomic(&dylib, meh_mac_room::PORT_INTERPOSE, 0o755)?;
    let dyld_export = format!("export {DYLD_INSERT_VAR}={}\n", shell_quote_path(&dylib)?);
    let mut environment = spec.environment.clone();
    let path = environment.get("PATH").cloned().unwrap_or_default();
    write_runtime_shims(layout, &path, &dyld_export)?;
    let bash_env = macos_dir.join("bash");
    write_atomic(&bash_env, dyld_export.as_bytes(), 0o644)?;
    let zshenv = format!("{dyld_export}[ ! -r ~/.zshenv ] || . ~/.zshenv\n");
    write_atomic(&macos_dir.join(".zshenv"), zshenv.as_bytes(), 0o644)?;
    for file in ZSH_RC_FILES {
        let source_cmd = format!("[ ! -r ~/{file} ] || . ~/{file}\n");
        write_atomic(&macos_dir.join(file), source_cmd.as_bytes(), 0o644)?;
    }

    let path_str = |path: &Path| path.display().to_string();
    let next_port_file = layout.inside_dir().join("next-port");
    let vars = [
        ("BASH_ENV", path_str(&bash_env)),
        ("ZDOTDIR", path_str(&macos_dir)),
        (
            BLOCK,
            Block::new(port_block_start, BLOCK_SIZE).said(&next_port_file),
        ),
        (DIRHELPER_SUFFIX_VAR, run_tag.to_owned()),
        ("GIT_CONFIG_NOSYSTEM", "1".to_owned()),
    ];
    environment.extend(vars.map(|(name, value)| (name.to_owned(), value)));
    let user_vars = USER_ENV_VARS.map(|name| (name.to_owned(), std::env::var(name)));
    environment.extend(
        user_vars
            .into_iter()
            .filter_map(|(name, value)| Some((name, value.ok()?))),
    );
    if let Some(root_certs) = root_certs {
        let cert_file = macos_dir.join("roots.pem");
        write_atomic(&cert_file, root_certs.as_bytes(), 0o644)?;
        environment.extend(CA_CERT_ENV_VARS.map(|name| (name.to_owned(), path_str(&cert_file))));
    }
    let xcconfig = write_xcode_config(layout, run_tag, &path)?;
    let folders = macos.user_folders.as_ref();
    let xcrun_db = folders.and_then(|folders| copy_xcrun_db(layout, folders).ok());
    let developer_vars = [
        (XCRUN_DB_NAME, xcrun_db),
        ("XCODE_XCCONFIG_FILE", xcconfig),
        ("DEVELOPER_DIR", macos.developer_dir.clone()),
        ("SDKROOT", macos.sdk_dir()),
    ];
    for (name, path) in developer_vars {
        environment.extend(path.map(|path| (name.to_owned(), path_str(&path))));
    }
    Ok(environment)
}
