use super::{
    macos_paths::{MacosPaths, UserFolders, XCRUN_DB_NAME},
    port_block,
    processes::SANDBOX_TAG_PREFIX,
};
use crate::habitat::sandbox::isolation::SandboxSpec;
use std::{
    fmt::Write as _,
    fs,
    iter::successors,
    path::{Component, Path, PathBuf},
};

const BASE_PROFILE: &str = include_str!("always.sb");
const READ_OPS: &str = "file-read* file-map-executable";
const WRITE_OPS: &str = "file-read* file-write* file-map-executable";
const MAX_SYMLINK_HOPS: usize = 32;
const SYSTEM_READ_PATHS: [&str; 25] = [
    "/System",
    "/bin",
    "/sbin",
    "/usr/bin",
    "/usr/lib",
    "/usr/libexec",
    "/usr/sbin",
    "/usr/share",
    "/Library/Apple",
    "/Library/Developer",
    "/Library/Frameworks/Python.framework",
    "/opt/homebrew/bin",
    "/opt/homebrew/Cellar",
    "/opt/homebrew/Frameworks",
    "/opt/homebrew/include",
    "/opt/homebrew/lib",
    "/opt/homebrew/opt",
    "/opt/homebrew/share",
    "/usr/local/bin",
    "/usr/local/Cellar",
    "/usr/local/Frameworks",
    "/usr/local/include",
    "/usr/local/lib",
    "/usr/local/opt",
    "/usr/local/share",
];

pub struct ProfileParams<'a> {
    pub mach_tags: &'a [String],
    pub proxy_port: u16,
    pub port_block_start: u16,
    pub dev_server_port: Option<u16>,
    pub symlinks: &'a [PathBuf],
}

struct ProfileBuilder(String);

fn sbpl_quote(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn resolve_first_symlink(path: &Path) -> Option<PathBuf> {
    let mut resolved = PathBuf::new();
    let mut components = path.components();
    while let Some(part) = components.next() {
        resolved.push(part);
        if let Ok(target) = fs::read_link(&resolved) {
            resolved.pop();
            for part in target.components() {
                match part {
                    Component::ParentDir => drop(resolved.pop()),
                    part => resolved.push(part),
                }
            }
            resolved.extend(components);
            return Some(resolved);
        }
    }
    None
}

fn expand_symlink_paths(path: &Path) -> Vec<String> {
    let hops = successors(Some(path.to_owned()), |current| {
        resolve_first_symlink(current)
    });
    let mut paths: Vec<_> = hops.take(MAX_SYMLINK_HOPS).collect();
    paths.extend(path.canonicalize().ok());
    paths.dedup();
    paths
        .iter()
        .filter_map(|path| path.to_str())
        .map(sbpl_quote)
        .collect()
}

impl ProfileBuilder {
    fn allow(&mut self, ops: &str, filter: &str) {
        let _ = writeln!(self.0, "(allow {ops} {filter})");
    }

    fn allow_subpath(&mut self, ops: &str, path: &Path) {
        for path in expand_symlink_paths(path) {
            self.allow(ops, &format!("(subpath {path})"));
            self.allow("file-read-metadata", &format!("(path-ancestors {path})"));
        }
    }

    fn allow_local_port(&mut self, port: u16) {
        let addr = format!("ip \"localhost:{port}\"");
        self.allow("network-bind network-inbound", &format!("(local {addr})"));
        self.allow_outbound_port(port);
    }

    fn allow_outbound_port(&mut self, port: u16) {
        let target = format!("(remote ip \"localhost:{port}\")");
        self.allow("network-outbound", &target);
    }

    fn allow_unix_sockets(&mut self, folder: &Path) {
        for path in expand_symlink_paths(folder) {
            let filter = format!("unix-socket (subpath {path})");
            self.allow("network-bind network-inbound", &format!("(local {filter})"));
            self.allow("network-outbound", &format!("(remote {filter})"));
        }
    }

    fn allow_darwin_temp_files(&mut self, folders: &UserFolders) {
        const HEX: &str = "[0-9A-F]+";
        let Some(temporary) = folders
            .temporary
            .to_str()
            .filter(|path| is_safe_regex_path(path))
        else {
            return;
        };
        let uuid_pattern = [HEX; 5].join("-");
        for pattern in [&*uuid_pattern, "Untitled-[A-Za-z0-9]+[.]uicatalog"] {
            let filter = format!("(regex #\"^{temporary}/{pattern}(/|-|$)\")");
            self.allow("file-read* file-write*", &filter);
        }
        let xcrun_db = sbpl_quote(&format!("{temporary}/{XCRUN_DB_NAME}"));
        self.allow("file-read*", &format!("(literal {xcrun_db})"));
    }
}

fn is_safe_regex_path(path: &str) -> bool {
    let allowed = |ch: char| ch.is_ascii_alphanumeric() || "/_-".contains(ch);
    path.chars().all(allowed)
}

pub fn system_readable_paths(macos: &MacosPaths) -> impl Iterator<Item = PathBuf> {
    let xcode = macos.xcode_app.iter().map(|app| app.join("Contents"));
    SYSTEM_READ_PATHS.iter().map(PathBuf::from).chain(xcode)
}

pub fn render(spec: &SandboxSpec, params: &ProfileParams, macos: &MacosPaths) -> String {
    let mut profile = ProfileBuilder(BASE_PROFILE.to_owned());
    for path in SYSTEM_READ_PATHS.map(sbpl_quote) {
        profile.allow(READ_OPS, &format!("(subpath {path})"));
    }
    for tag in params
        .mach_tags
        .iter()
        .map(String::as_str)
        .chain([SANDBOX_TAG_PREFIX])
    {
        profile.allow("mach-lookup", &format!("(global-name {})", sbpl_quote(tag)));
    }
    if let Some(app) = &macos.xcode_app {
        profile.allow_subpath(READ_OPS, &app.join("Contents"));
    }
    let layout = &spec.layout;
    for path in spec.read_paths.iter().chain([&layout.shared_dir()]) {
        profile.allow_subpath(READ_OPS, path);
    }
    let writable_roots = [spec.work_dir.clone(), layout.inside_dir()];
    for path in writable_roots.iter().chain(&spec.write_paths) {
        profile.allow_subpath(WRITE_OPS, path);
    }
    for path in &writable_roots {
        profile.allow_unix_sockets(path);
    }
    for link in params
        .symlinks
        .iter()
        .flat_map(|link| expand_symlink_paths(link))
    {
        profile.allow("file-read*", &format!("(literal {link})"));
        profile.allow("file-read-metadata", &format!("(path-ancestors {link})"));
    }
    if let Some(folders) = &macos.user_folders {
        profile.allow_darwin_temp_files(folders);
    }
    profile.allow_outbound_port(params.proxy_port);
    for port in port_block::port_range(params.port_block_start).chain(params.dev_server_port) {
        profile.allow_local_port(port);
    }
    profile.0
}
