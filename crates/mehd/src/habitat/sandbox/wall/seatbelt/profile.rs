use super::{
    block,
    names::OF_EVERY_ROOM,
    of_apple::{Apple, TOOLS, UserFolders},
};
use crate::habitat::sandbox::wall::Behind;
use std::{
    fmt::Write as _,
    fs,
    iter::successors,
    path::{Component, Path, PathBuf},
};

const ALWAYS: &str = include_str!("always.sb");
const READ: &str = "file-read* file-map-executable";
const WRITE: &str = "file-read* file-write* file-map-executable";
const MOST_LINKS: usize = 32;
const OF_THE_SYSTEM: [&str; 25] = [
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

pub struct Its<'a> {
    pub names: &'a [String],
    pub door: u16,
    pub block: u16,
    pub dev_server: Option<u16>,
    pub links: &'a [PathBuf],
}

struct Rules(String);

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn past_its_first_link(path: &Path) -> Option<PathBuf> {
    let mut really = PathBuf::new();
    let mut parts = path.components();
    while let Some(part) = parts.next() {
        really.push(part);
        if let Ok(to) = fs::read_link(&really) {
            really.pop();
            for part in to.components() {
                match part {
                    Component::ParentDir => drop(really.pop()),
                    part => really.push(part),
                }
            }
            really.extend(parts);
            return Some(really);
        }
    }
    None
}

fn every_name_of(path: &Path) -> Vec<String> {
    let on_the_way = successors(Some(path.to_owned()), |its| past_its_first_link(its));
    let mut all: Vec<_> = on_the_way.take(MOST_LINKS).collect();
    all.extend(path.canonicalize().ok());
    all.dedup();
    all.iter()
        .filter_map(|path| path.to_str())
        .map(quoted)
        .collect()
}

impl Rules {
    fn allow(&mut self, what: &str, to: &str) {
        let _ = writeln!(self.0, "(allow {what} {to})");
    }

    fn folder(&mut self, what: &str, path: &Path) {
        for path in every_name_of(path) {
            self.allow(what, &format!("(subpath {path})"));
            self.allow("file-read-metadata", &format!("(path-ancestors {path})"));
        }
    }

    fn port(&mut self, port: u16) {
        let at = format!("ip \"localhost:{port}\"");
        self.allow("network-bind network-inbound", &format!("(local {at})"));
        self.reach(port);
    }

    fn reach(&mut self, port: u16) {
        let to = format!("(remote ip \"localhost:{port}\")");
        self.allow("network-outbound", &to);
    }

    fn sockets(&mut self, folder: &Path) {
        for path in every_name_of(folder) {
            let within = format!("unix-socket (subpath {path})");
            self.allow("network-bind network-inbound", &format!("(local {within})"));
            self.allow("network-outbound", &format!("(remote {within})"));
        }
    }

    fn whats_apples(&mut self, folders: &UserFolders) {
        const HEX: &str = "[0-9A-F]+";
        let Some(temporary) = folders.temporary.to_str().filter(|path| is_plain(path)) else {
            return;
        };
        let made_up = [HEX; 5].join("-");
        for name in [&*made_up, "Untitled-[A-Za-z0-9]+[.]uicatalog"] {
            let its = format!("(regex #\"^{temporary}/{name}(/|-|$)\")");
            self.allow("file-read* file-write*", &its);
        }
        let tools = quoted(&format!("{temporary}/{TOOLS}"));
        self.allow("file-read*", &format!("(literal {tools})"));
    }
}

fn is_plain(path: &str) -> bool {
    let plain = |it: char| it.is_ascii_alphanumeric() || "/_-".contains(it);
    path.chars().all(plain)
}

pub fn of_everyone(apple: &Apple) -> impl Iterator<Item = PathBuf> {
    let xcode = apple.xcode.iter().map(|app| app.join("Contents"));
    OF_THE_SYSTEM.iter().map(PathBuf::from).chain(xcode)
}

pub fn of(behind: &Behind, its: &Its, apple: &Apple) -> String {
    let mut rules = Rules(ALWAYS.to_owned());
    for path in OF_THE_SYSTEM.map(quoted) {
        rules.allow(READ, &format!("(subpath {path})"));
    }
    for name in its.names.iter().map(String::as_str).chain([OF_EVERY_ROOM]) {
        rules.allow("mach-lookup", &format!("(global-name {})", quoted(name)));
    }
    if let Some(app) = &apple.xcode {
        rules.folder(READ, &app.join("Contents"));
    }
    let layout = &behind.room;
    for path in behind.reads.iter().chain([&layout.shared_dir()]) {
        rules.folder(READ, path);
    }
    let own = [behind.work.clone(), layout.inside_dir()];
    for path in own.iter().chain(&behind.writes) {
        rules.folder(WRITE, path);
    }
    for path in &own {
        rules.sockets(path);
    }
    for link in its.links.iter().flat_map(|link| every_name_of(link)) {
        rules.allow("file-read*", &format!("(literal {link})"));
        rules.allow("file-read-metadata", &format!("(path-ancestors {link})"));
    }
    if let Some(folders) = &apple.folders {
        rules.whats_apples(folders);
    }
    rules.reach(its.door);
    for port in block::ports(its.block).chain(its.dev_server) {
        rules.port(port);
    }
    rules.0
}
