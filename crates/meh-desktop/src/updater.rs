use crate::{prefs::Folder, without_window};
use meh_link::{
    notice::{Notice, Notices, newest_nightly},
    release::{BuildNumber, Channel, Feed, ReleaseError, ReleaseKeys, Version},
};
use std::{
    io,
    path::{Path, PathBuf},
    process::Command,
};

const PROGRAM: &str = "meh-app";

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error(transparent)]
    Release(#[from] ReleaseError),
    #[error("couldn't write to {at}: {error}")]
    Write { at: String, error: io::Error },
    #[error("couldn't unpack it: {0}")]
    Unpack(String),
    #[error("version {0} doesn't run on this device")]
    DoesntRun(Version),
    #[error("Apple's signature on it is wrong, so it wasn't used")]
    AppleSignature,
    #[error("{0}")]
    ByHand(&'static str),
    #[error("it stopped before it was done")]
    Stopped,
}

type Result<T> = std::result::Result<T, UpdateError>;

#[derive(Clone, Debug, PartialEq)]
enum Place {
    LinuxFolder(PathBuf),
    MacBundle(PathBuf),
    WindowsInstall,
    ByHand(&'static str),
}

const BY_PACKAGE_MANAGER: &str = "Your package manager installed meh, so it updates meh too";
const NOT_IN_APPLICATIONS: &str = "Move meh to Applications, and it can update itself";
const NOT_WRITABLE: &str = "meh can't write to its own folder, so download it and replace it";

impl Place {
    fn of(program: &Path) -> Self {
        let folder = program.parent().unwrap_or(program);
        if cfg!(windows) {
            let installed = folder.join("uninstall.exe").is_file();
            return if installed {
                Self::WindowsInstall
            } else {
                Self::ByHand(NOT_WRITABLE)
            };
        }
        let bundle = program
            .ancestors()
            .find(|path| path.extension().is_some_and(|end| end == "app"));
        if let Some(bundle) = bundle {
            let runs_from_a_copy = bundle.components().any(|part| {
                part.as_os_str() == "AppTranslocation" || part.as_os_str() == "Volumes"
            });
            return if runs_from_a_copy || !is_writable(bundle.parent().unwrap_or(bundle)) {
                Self::ByHand(NOT_IN_APPLICATIONS)
            } else {
                Self::MacBundle(bundle.to_owned())
            };
        }
        if folder.starts_with("/usr") || folder.starts_with("/nix") || folder.starts_with("/opt") {
            Self::ByHand(BY_PACKAGE_MANAGER)
        } else if is_writable(folder) {
            Self::LinuxFolder(folder.to_owned())
        } else {
            Self::ByHand(NOT_WRITABLE)
        }
    }

    fn package(&self) -> Option<String> {
        let chip = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x64"
        };
        match self {
            Self::LinuxFolder(_) => Some(format!("meh-linux-{chip}.tar.gz")),
            Self::MacBundle(_) => Some(format!("meh-mac-{chip}.dmg")),
            Self::WindowsInstall => Some(format!("meh-windows-{chip}.exe")),
            Self::ByHand(_) => None,
        }
    }
}

fn is_writable(folder: &Path) -> bool {
    let trial = folder.join(format!(".meh-{}", std::process::id()));
    let written = std::fs::write(&trial, b"").is_ok();
    let _ = std::fs::remove_file(trial);
    written
}

#[derive(Clone, Debug)]
pub struct Updater {
    program: PathBuf,
    place: Place,
    downloads: PathBuf,
    notices: Notices,
    nightlies: Option<Notices>,
    feed: Feed,
    keys: ReleaseKeys,
}

impl Updater {
    pub fn new(folder: &Folder) -> Option<Self> {
        if Channel::built_for() == Channel::Dev {
            return None;
        }
        let keys = ReleaseKeys::BUILT_IN?;
        let program = std::env::current_exe().ok()?.canonicalize().ok()?;
        let updater = Self {
            place: Place::of(&program),
            program,
            downloads: folder.0.join("updates"),
            notices: Notices::of_releases(keys, &folder.0),
            nightlies: Notices::of_nightlies(keys, &folder.0),
            feed: Feed::default(),
            keys,
        };
        let _ = std::fs::remove_dir_all(&updater.downloads);
        if let Some(notice) = updater.notices.kept() {
            notice.apply_to_reports();
        }
        Some(updater)
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn by_hand(&self) -> Option<&'static str> {
        match self.place {
            Place::ByHand(why) => Some(why),
            _ => None,
        }
    }

    pub async fn newer(&self, channel: Channel) -> Result<Option<Newer>> {
        let release = self.notices.look().await?;
        release.apply_to_reports();
        let follows = app_follows(channel);
        let nightlies = self.nightlies.as_ref();
        let nightlies = nightlies.filter(|_| follows == Channel::Nightly && !release.no_nightlies);
        let nightly = match nightlies {
            Some(nightlies) => Some(nightlies.look().await?),
            None => None,
        };
        let leaves_nightlies =
            follows == Channel::Stable && Channel::built_for() == Channel::Nightly;
        let own = BuildNumber::own();
        Ok(newest(&release, nightly.as_ref(), own, leaves_nightlies))
    }

    pub async fn prepare(&self, newer: Newer) -> Result<Prepared> {
        let version = newer.version;
        let keys = match newer.is_nightly {
            true => self.keys,
            false => self.keys.release_only(),
        };
        let Some(package) = self.place.package() else {
            return Err(UpdateError::ByHand(self.by_hand().unwrap_or(NOT_WRITABLE)));
        };
        let folder = self.downloads.join(version.to_string());
        let write = |error| UpdateError::Write {
            at: folder.display().to_string(),
            error,
        };
        std::fs::create_dir_all(&folder).map_err(write)?;
        let download = folder.join(&package);
        self.feed.get(version, &package, keys, &download).await?;
        let place = self.place.clone();
        meh_telemetry::blocking(move || place.unpack(&download, version))
            .await
            .unwrap_or(Err(UpdateError::Stopped))
    }
}

pub fn app_follows(channel: Channel) -> Channel {
    match channel {
        Channel::Dev => Channel::built_for(),
        channel => channel,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Newer {
    pub version: Version,
    pub is_nightly: bool,
}

fn newest(
    release: &Notice,
    nightly: Option<&Notice>,
    own: BuildNumber,
    leaves_nightlies: bool,
) -> Option<Newer> {
    let nightly = newest_nightly(release, nightly);
    let newest = nightly.unwrap_or(release);
    let is_newer = newest.build > own || (leaves_nightlies && newest.build == own);
    is_newer.then_some(Newer {
        version: newest.version,
        is_nightly: nightly.is_some(),
    })
}

#[derive(Debug)]
pub struct Prepared {
    pub version: Version,
    swap: Swap,
}

#[derive(Debug)]
enum Swap {
    Files { from: PathBuf, to: PathBuf },
    Bundle { from: PathBuf, to: PathBuf },
    Setup(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Then {
    Quit,
    OpenAgain,
}

impl Prepared {
    pub fn opens_by_itself(&self) -> bool {
        matches!(self.swap, Swap::Setup(_))
    }

    pub fn swap_in(self, then: Then) -> io::Result<()> {
        match self.swap {
            Swap::Files { from, to } => swap_files(&from, &to),
            Swap::Bundle { from, to } => swap_bundle(&from, &to),
            Swap::Setup(setup) => {
                let mut command = Command::new(setup);
                command.arg("/S");
                if then == Then::OpenAgain {
                    command.arg("/OPEN");
                }
                without_window(&mut command);
                command.spawn().map(drop)
            }
        }
    }
}

impl Place {
    fn unpack(&self, download: &Path, version: Version) -> Result<Prepared> {
        let swap = match self {
            Self::LinuxFolder(to) => unpack_files(download, to, version)?,
            Self::MacBundle(to) => unpack_bundle(download, to, version)?,
            Self::WindowsInstall => Swap::Setup(download.to_owned()),
            Self::ByHand(why) => return Err(UpdateError::ByHand(why)),
        };
        Ok(Prepared { version, swap })
    }
}

fn run(command: &mut Command) -> Result<String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let output = command
        .output()
        .map_err(|error| UpdateError::Unpack(format!("{name}: {error}")))?;
    if output.status.success() {
        let mut said = String::from_utf8_lossy(&output.stdout).into_owned();
        said.push_str(&String::from_utf8_lossy(&output.stderr));
        return Ok(said);
    }
    let said = String::from_utf8_lossy(&output.stderr);
    Err(UpdateError::Unpack(format!("{name}: {}", said.trim())))
}

fn says_it_is(program: &Path, version: Version) -> Result<()> {
    let said = run(Command::new(program).arg("--version"));
    let is_it = said.is_ok_and(|said| {
        said.trim()
            .strip_prefix("meh ")
            .and_then(|said| said.parse().ok())
            == Some(version)
    });
    is_it.then_some(()).ok_or(UpdateError::DoesntRun(version))
}

fn empty(folder: &Path) -> Result<()> {
    let _ = std::fs::remove_dir_all(folder);
    std::fs::create_dir_all(folder).map_err(|error| UpdateError::Write {
        at: folder.display().to_string(),
        error,
    })
}

fn unpack_files(archive: &Path, to: &Path, version: Version) -> Result<Swap> {
    let from = to.join(".next");
    empty(&from)?;
    let mut tar = Command::new("tar");
    tar.args(["--strip-components=1", "--no-same-owner", "-xzf"]);
    run(tar.arg(archive).arg("-C").arg(&from))?;
    says_it_is(&from.join(PROGRAM), version)?;
    Ok(Swap::Files {
        from,
        to: to.to_owned(),
    })
}

fn swap_files(from: &Path, to: &Path) -> io::Result<()> {
    let mut names = vec![];
    for entry in std::fs::read_dir(from)? {
        names.push(entry?.file_name());
    }
    names.sort_by_key(|name| name == PROGRAM);
    for name in names {
        let (new, old) = (from.join(&name), to.join(&name));
        if old.is_dir() {
            std::fs::remove_dir_all(&old)?;
        }
        std::fs::rename(new, old)?;
    }
    std::fs::remove_dir_all(from)
}

fn unpack_bundle(disk: &Path, to: &Path, version: Version) -> Result<Swap> {
    let mount = disk.with_extension("disk");
    empty(&mount)?;
    let mut attach = Command::new("hdiutil");
    attach.args(["attach", "-quiet", "-nobrowse", "-readonly", "-mountpoint"]);
    run(attach.arg(&mount).arg(disk))?;
    let from = to.with_file_name(".meh-next.app");
    let _ = std::fs::remove_dir_all(&from);
    let copied = run(Command::new("ditto").arg(mount.join("meh.app")).arg(&from));
    let _ = run(Command::new("hdiutil")
        .args(["detach", "-quiet"])
        .arg(&mount));
    copied?;
    let mut verify = Command::new("codesign");
    verify.args(["--verify", "--deep", "--strict"]);
    let signed_right = run(verify.arg(&from)).is_ok();
    if !signed_right || !is_same_team(apple_team(to), apple_team(&from)) {
        let _ = std::fs::remove_dir_all(&from);
        return Err(UpdateError::AppleSignature);
    }
    says_it_is(&from.join("Contents/MacOS").join(PROGRAM), version)?;
    Ok(Swap::Bundle {
        from,
        to: to.to_owned(),
    })
}

fn apple_team(bundle: &Path) -> Option<String> {
    let mut show = Command::new("codesign");
    let said = run(show.args(["--display", "--verbose=2"]).arg(bundle)).ok()?;
    read_team(&said)
}

fn read_team(said: &str) -> Option<String> {
    let team = said
        .lines()
        .find_map(|line| line.strip_prefix("TeamIdentifier="))?;
    (team != "not set").then(|| team.to_owned())
}

fn is_same_team(now: Option<String>, next: Option<String>) -> bool {
    now.is_none() || now == next
}

fn swap_bundle(from: &Path, to: &Path) -> io::Result<()> {
    trade_places(from, to)?;
    let _ = std::fs::remove_dir_all(from);
    Ok(())
}

#[cfg(unix)]
fn trade_places(one: &Path, other: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    Ok(renameat_with(CWD, one, CWD, other, RenameFlags::EXCHANGE)?)
}

#[cfg(windows)]
fn trade_places(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    struct Scratch(meh_testing::TestDir);

    impl Scratch {
        fn new() -> Self {
            Self(meh_testing::TestDir::new())
        }

        fn program(&self, at: &str, says: &str) {
            let at = self.0.join(at);
            crate::pretend::program(&at, &format!("#!/bin/sh\necho {says}\n"));
        }

        fn archive(&self) -> PathBuf {
            let archive = self.0.join("meh.tar.gz");
            let mut tar = Command::new("tar");
            run(tar
                .arg("-czf")
                .arg(&archive)
                .arg("-C")
                .arg(&self.0)
                .arg("meh"))
            .unwrap();
            archive
        }
    }

    fn version(text: &str) -> Version {
        text.parse().unwrap()
    }

    fn notice(says: &str, build: u32) -> Notice {
        Notice {
            at: 0,
            version: version(says),
            build: BuildNumber::new(build),
            no_nightlies: false,
            newest_agents: Default::default(),
            newest_commands: Default::default(),
            reports: Default::default(),
            text: String::new(),
        }
    }

    #[test]
    fn the_highest_build_number_of_its_channel_is_the_newest() {
        let release = notice("0.2.0", 20);
        let (old, new) = (notice("0.2.0-dev.19", 19), notice("0.3.0-dev.30", 30));
        let found = |nightly, own, leaves| {
            let newer = newest(&release, nightly, BuildNumber::new(own), leaves)?;
            Some((newer.version.to_string(), newer.is_nightly))
        };
        let release_is_newer = Some(("0.2.0".to_owned(), false));
        assert_eq!(found(None, 10, false), release_is_newer);
        assert_eq!(found(Some(&old), 10, false), release_is_newer);
        let nightly_is_newer = Some(("0.3.0-dev.30".to_owned(), true));
        assert_eq!(found(Some(&new), 25, false), nightly_is_newer);
        assert_eq!(found(Some(&new), 30, false), None);
        let stops = Notice {
            no_nightlies: true,
            ..release.clone()
        };
        let newer = newest(&stops, Some(&new), BuildNumber::new(10), false);
        assert_eq!(newer.map(|it| it.is_nightly), Some(false));
        assert_eq!(found(None, 20, false), None);
        assert_eq!(
            found(None, 20, true),
            release_is_newer,
            "it's the signed release"
        );
        assert_eq!(found(None, 21, true), None, "never to a lower number");
    }

    #[test]
    fn a_gateway_on_dev_leaves_an_app_on_its_own_channel() {
        assert_eq!(app_follows(Channel::Dev), Channel::built_for());
        for channel in [Channel::Stable, Channel::Nightly] {
            assert_eq!(app_follows(channel), channel);
        }
    }

    #[test]
    fn a_folder_gets_the_new_files_and_keeps_yours() {
        let scratch = Scratch::new();
        scratch.program("meh/meh-app", "meh 0.2.0");
        scratch.program("meh/mehd-linux-x64", "meh 0.2.0");
        scratch.program("meh/speech/meh-speech", "new");
        scratch.program("here/meh-app", "meh 0.1.0");
        scratch.program("here/speech/meh-speech", "old");
        scratch.program("here/speech/dropped-since", "old");
        std::fs::write(scratch.0.join("here/notes"), "mine").unwrap();
        let here = scratch.0.join("here");
        let place = Place::LinuxFolder(here.clone());

        let prepared = place.unpack(&scratch.archive(), version("0.2.0")).unwrap();
        assert!(says_it_is(&here.join(PROGRAM), version("0.1.0")).is_ok());
        assert!(!prepared.opens_by_itself());

        prepared.swap_in(Then::Quit).unwrap();
        assert!(says_it_is(&here.join(PROGRAM), version("0.2.0")).is_ok());
        assert!(here.join("mehd-linux-x64").is_file());
        assert!(here.join("speech/meh-speech").is_file());
        assert!(!here.join("speech/dropped-since").exists());
        assert_eq!(std::fs::read(here.join("notes")).unwrap(), b"mine");
        assert!(!here.join(".next").exists());
    }

    #[test]
    fn one_that_doesnt_run_here_is_never_swapped_in() {
        let scratch = Scratch::new();
        scratch.program("meh/meh-app", "libwebkit is missing");
        scratch.program("here/meh-app", "meh 0.1.0");
        let place = Place::LinuxFolder(scratch.0.join("here"));
        let refused = place.unpack(&scratch.archive(), version("0.2.0"));
        assert!(matches!(refused, Err(UpdateError::DoesntRun(_))));
    }

    #[test]
    fn a_bundle_is_swapped_whole() {
        let scratch = Scratch::new();
        scratch.program("meh.app/Contents/MacOS/meh-app", "meh 0.1.0");
        scratch.program(".meh-next.app/Contents/MacOS/meh-app", "meh 0.2.0");
        let (to, from) = (scratch.0.join("meh.app"), scratch.0.join(".meh-next.app"));
        swap_bundle(&from, &to).unwrap();
        assert!(says_it_is(&to.join("Contents/MacOS/meh-app"), version("0.2.0")).is_ok());
        assert_eq!(std::fs::read_dir(&scratch.0).unwrap().count(), 1);

        assert!(swap_bundle(&from, &to).is_err());
        assert!(says_it_is(&to.join("Contents/MacOS/meh-app"), version("0.2.0")).is_ok());
    }

    #[test]
    #[cfg(not(windows))]
    fn who_updates_it_depends_on_where_it_is() {
        let scratch = Scratch::new();
        std::fs::create_dir_all(scratch.0.join("meh.app/Contents/MacOS")).unwrap();
        let in_folder = scratch.0.join("meh-app");
        let in_bundle = scratch.0.join("meh.app/Contents/MacOS/meh-app");
        assert_eq!(Place::of(&in_folder), Place::LinuxFolder(scratch.0.clone()));
        assert_eq!(
            Place::of(&in_bundle),
            Place::MacBundle(scratch.0.join("meh.app"))
        );
        for (at, why) in [
            ("/usr/lib/meh/meh-app", BY_PACKAGE_MANAGER),
            (
                "/Volumes/meh/meh.app/Contents/MacOS/meh-app",
                NOT_IN_APPLICATIONS,
            ),
            ("/nowhere/meh-app", NOT_WRITABLE),
        ] {
            assert_eq!(Place::of(Path::new(at)), Place::ByHand(why), "{at}");
        }
    }

    #[test]
    fn another_teams_signature_isnt_ours() {
        let ours = read_team("Identifier=tools.meh\nTeamIdentifier=ABC123\n");
        let unsigned = read_team("Signature=adhoc\nTeamIdentifier=not set\n");
        assert_eq!(ours.as_deref(), Some("ABC123"));
        assert_eq!(unsigned, None);
        assert!(is_same_team(ours.clone(), ours.clone()));
        assert!(is_same_team(None, ours.clone()));
        assert!(!is_same_team(ours.clone(), None));
        assert!(!is_same_team(ours, Some("XYZ789".into())));
    }
}
