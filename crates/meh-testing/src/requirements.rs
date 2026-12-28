use std::{
    fmt::{self, Display, Formatter},
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

const SKIPPED_GO_IN: &str = "MEH_TESTS_SKIPPED_GO_IN";

#[derive(Clone, Copy)]
pub enum Requirement<'a> {
    LimitsOnPorts,
    Sandboxes,
    Chrome(Option<&'a Path>),
    Program(&'a str),
    CargoFromRustup,
    VideoDecoder { is_here: bool },
}

impl Requirement<'_> {
    fn is_met(self) -> bool {
        match self {
            Self::LimitsOnPorts => limits_ports(),
            Self::Sandboxes => has_sandboxes(),
            Self::Chrome(program) => program.is_some_and(|its| runs(its, &["--version"])),
            Self::Program(name) => runs(Path::new(name), &["--version"]),
            Self::CargoFromRustup => has_cargo_from_rustup(),
            Self::VideoDecoder { is_here } => is_here,
        }
    }
}

impl Display for Requirement<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::LimitsOnPorts => "a kernel that can limit ports, from Linux 6.7",
            Self::Sandboxes => "sandboxes, so bubblewrap that may run, and not in WSL",
            Self::Chrome(_) => "a Chrome that starts",
            Self::Program(name) => return write!(f, "a {name} that starts"),
            Self::CargoFromRustup => "a cargo from rustup in the home folder",
            Self::VideoDecoder { .. } => "a video decoder",
        })
    }
}

#[track_caller]
pub fn require(requirement: Requirement<'_>) {
    let list = std::env::var_os(SKIPPED_GO_IN).map(PathBuf::from);
    if !requirement.is_met() {
        skipped(requirement, list.as_deref());
        std::process::exit(0);
    }
}

#[track_caller]
fn skipped(requirement: Requirement<'_>, list: Option<&Path>) {
    let Some(list) = list else {
        panic!("this computer lacks what this test needs: {requirement}");
    };
    let test = std::thread::current();
    let line = format!("{requirement}\t{}\n", test.name().unwrap_or_default());
    let mut list = OpenOptions::new()
        .create(true)
        .append(true)
        .open(list)
        .unwrap();
    list.write_all(line.as_bytes()).unwrap();
}

fn runs(program: &Path, args: &[&str]) -> bool {
    let ends = Command::new(program).args(args).output();
    ends.is_ok_and(|its| its.status.success())
}

fn has_sandboxes() -> bool {
    let by_bubblewrap = ["--unshare-all", "--ro-bind", "/", "/", "true"];
    !cfg!(target_os = "linux") || (!is_wsl() && runs(Path::new("bwrap"), &by_bubblewrap))
}

fn has_cargo_from_rustup() -> bool {
    let home = std::env::home_dir().unwrap_or_default();
    home.join(".rustup").is_dir() && home.join(".cargo/bin/cargo").exists()
}

fn is_wsl() -> bool {
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    kernel.to_lowercase().contains("microsoft")
}

#[cfg(target_os = "linux")]
fn limits_ports() -> bool {
    use landlock::{AccessNet, CompatLevel, Compatible, Ruleset, RulesetAttr};
    Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessNet::ConnectTcp)
        .and_then(Ruleset::create)
        .is_ok()
}

#[cfg(not(target_os = "linux"))]
fn limits_ports() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TestDir;

    #[test]
    fn a_program_that_isnt_there_or_doesnt_start_isnt_enough() {
        let is_met = |program| Requirement::Chrome(program).is_met();
        assert!(!is_met(None));
        assert!(!is_met(Some(Path::new("/nowhere/chrome"))));
        assert!(!is_met(Some(Path::new("false"))));
        assert!(is_met(Some(Path::new("true"))));
        assert!(!Requirement::Program("nowhere-to-be-found").is_met());
        assert!(Requirement::Program("cargo").is_met());
    }

    #[test]
    fn whats_skipped_is_listed_with_what_it_needs() {
        let folder = TestDir::new();
        let list = folder.join("skipped");
        skipped(Requirement::Chrome(None), Some(&list));
        skipped(Requirement::Chrome(None), Some(&list));
        let test = "requirements::tests::whats_skipped_is_listed_with_what_it_needs";
        let line = format!("a Chrome that starts\t{test}\n");
        assert_eq!(std::fs::read_to_string(list).unwrap(), line.repeat(2));
    }

    #[test]
    #[should_panic(expected = "lacks what this test needs: a Chrome that starts")]
    fn a_test_nobody_lists_fails() {
        skipped(Requirement::Chrome(None), None);
    }
}
