use super::{
    Desk,
    extensions::{fits_here, folder_of, keep_only},
    last_used,
};
use crate::{
    commands::{
        AskToRun, Run,
        door::{self, Leads, Opened},
        stand_in,
    },
    install, log_error,
    private::{bring_folder_to_disk, bring_to_disk},
    search_path,
    words::say,
};
use meh_link::{
    api::door::{AskThroughDoor, opened_for},
    release::download,
    shared::State,
};
use meh_proto::{
    extension::{Command, Download, ExtensionId, FilledIn, ours_in},
    id::ThreadId,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

pub const FETCHED: &str = "commands";
const STAND_INS: &str = "bin";
const FOR_ONE_RUN: &str = ".runs";
const CHANGED: &str = "that changed in meh meanwhile. Run it again";
const KEEP_UNUSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);

type Running = Arc<Mutex<BTreeMap<PathBuf, usize>>>;

#[derive(Default)]
pub struct Commands {
    getting: Arc<tokio::sync::Mutex<()>>,
    running: Running,
    laying: Mutex<()>,
}

struct Brought {
    extension: ExtensionId,
    command: Command,
    download: Download,
}

struct Runs {
    root: PathBuf,
    program: PathBuf,
    files: PathBuf,
    running: Running,
}

impl Runs {
    fn begins(root: PathBuf, name: &str, fetched: &Path, running: &Running) -> io::Result<Self> {
        let program = root.join(name);
        let files = format!("{:032x}", rand::random::<u128>());
        let files = fetched.join(FOR_ONE_RUN).join(files);
        let mut all = running.lock().unwrap();
        for folder in [&root, &files] {
            *all.entry(folder.clone()).or_default() += 1;
        }
        drop(all);
        let its = Self {
            root,
            program,
            files,
            running: running.clone(),
        };
        let mut only_yours = fs::DirBuilder::new();
        only_yours.recursive(true).mode(0o700).create(&its.files)?;
        Ok(its)
    }
}

impl Drop for Runs {
    fn drop(&mut self) {
        let (root, files) = (self.root.clone(), self.files.clone());
        let running = self.running.clone();
        meh_telemetry::blocking(move || {
            log_error(
                "couldn't remove a command's files",
                fs::remove_dir_all(&files),
            );
            let mut all = running.lock().unwrap();
            for folder in [&root, &files] {
                let runs = all.entry(folder.clone()).or_default();
                *runs = runs.saturating_sub(1);
                if *runs == 0 {
                    all.remove(folder);
                }
            }
        });
    }
}

fn all_brought(state: &State) -> BTreeMap<String, Brought> {
    let Ok(system) = install::system() else {
        return BTreeMap::new();
    };
    let mut all = BTreeMap::new();
    for (id, kept) in &state.extensions {
        let ours = ours_in(&kept.manifest).ok();
        let ours = ours.filter(fits_here);
        let Some((extension, ours)) = id.parse::<ExtensionId>().ok().zip(ours) else {
            continue;
        };
        for (name, command) in ours.commands {
            let is_its = state.whose_command(&name) == Some(extension);
            if let Some(download) = command.download(system).cloned().filter(|_| is_its) {
                let brought = Brought {
                    extension,
                    command,
                    download,
                };
                all.insert(name, brought);
            }
        }
    }
    all
}

fn named(name: &str, command: &Command, download: &Download) -> String {
    let sum = download.sha256.get(..12).unwrap_or_default();
    format!("{name}-{}-{sum}", command.version())
}

fn keeps(coming: &Path, program: &Path) -> io::Result<()> {
    fs::set_permissions(coming, fs::Permissions::from_mode(0o755))?;
    bring_to_disk(coming)?;
    fs::rename(coming, program)?;
    bring_folder_to_disk(program)
}

async fn get(name: String, version: String, from: Download, root: PathBuf) -> Result<(), String> {
    let program = root.join(&name);
    fs::create_dir_all(&root).map_err(say)?;
    last_used::is_now(&root).map_err(say)?;
    if fs::symlink_metadata(&program).is_ok_and(|its| its.is_file()) {
        return Ok(());
    }
    let coming = root.join(format!(".{name}.coming"));
    let got = download(&from.url, &from.sha256, &coming).await;
    let got = match got.map_err(|why| why.to_string()) {
        Ok(()) => {
            let kept = meh_telemetry::blocking(move || keeps(&coming, &program));
            kept.await.map_err(say)?.map_err(say)
        }
        Err(why) => Err(why),
    };
    got.map_err(|why| {
        let _ = fs::remove_dir_all(&root);
        format!("couldn't get {name} {version}: {why}")
    })
}

impl Commands {
    async fn ready(
        &self,
        name: &str,
        brought: &Brought,
        fetched: &Path,
        folder: &str,
    ) -> Result<Runs, String> {
        let Brought {
            command, download, ..
        } = brought;
        let root = fetched.join(folder).join(named(name, command, download));
        let (getting, running) = (self.getting.clone(), self.running.clone());
        let version = command.version().to_owned();
        let gets = get(name.to_owned(), version, download.clone(), root.clone());
        let (name, fetched) = (name.to_owned(), fetched.to_owned());
        let gets = tokio::spawn(async move {
            let _one = getting.lock().await;
            gets.await?;
            Runs::begins(root, &name, &fetched, &running).map_err(say)
        });
        gets.await.map_err(say)?
    }

    fn remove_unused(&self, all: &Path, wanted: &BTreeSet<(String, String)>) -> io::Result<()> {
        let Ok(_nothing_comes) = self.getting.try_lock() else {
            return Ok(());
        };
        let running = self.running.lock().unwrap().clone();
        keep_only(all, |folder, its| {
            let root = all.join(folder).join(its);
            let is_wanted = wanted.contains(&(folder.to_owned(), its.to_owned()));
            running.contains_key(&root) || is_wanted && last_used::is_within(&root, KEEP_UNUSED)
        })
    }
}

pub fn all_wanted(state: &State) -> BTreeSet<(String, String)> {
    let all = all_brought(state).into_iter();
    let all = all.map(|(name, its)| {
        let folder = folder_of(state, its.extension.as_str());
        (folder, named(&name, &its.command, &its.download))
    });
    all.collect()
}

impl Desk {
    pub(super) fn remove_unused_commands(
        &self,
        all: &Path,
        wanted: &BTreeSet<(String, String)>,
    ) -> io::Result<()> {
        self.0.commands.remove_unused(all, wanted)
    }

    fn stand_ins(&self) -> PathBuf {
        self.home().extensions().join(STAND_INS)
    }

    pub fn lay_out_commands(&self, path: Option<&str>) {
        let Some(state) = self.heard_state() else {
            return;
        };
        let names: BTreeSet<_> = all_brought(&state).into_keys().collect();
        let _one = self.0.commands.laying.lock().unwrap();
        let laid_out = std::env::current_exe()
            .and_then(|mehd| stand_in::lay_out(&self.stand_ins(), &mehd, &names));
        log_error("couldn't lay out commands", laid_out);
        let latest = search_path::latest().map(|(_, path)| path);
        if let Some(path) = path.map(str::to_owned).or(latest) {
            let its = |name: &String| stand_in::somebodys_own(&path, name).is_some();
            let own = names.into_iter().filter(its).collect();
            self.set_info(|info| info.extensions.own_commands = own);
        }
    }

    pub fn with_commands(&self, path: String) -> String {
        self.lay_out_commands(Some(&path));
        let folder = self.stand_ins();
        let all = std::env::split_paths(&path).chain([folder]);
        match std::env::join_paths(all) {
            Ok(all) => all.to_string_lossy().into_owned(),
            Err(_) => path,
        }
    }

    pub async fn run_command(&self, thread: ThreadId, asked: AskToRun) -> Result<Run, String> {
        let AskToRun { name, around } = asked;
        let looks = || {
            let state = self.state();
            let brought = all_brought(&state).remove(&name);
            let brought = brought.ok_or_else(|| format!("{name} was removed from meh"))?;
            let opened_for = opened_for(&state, brought.extension, &name)?;
            Ok::<_, String>((state, brought, opened_for))
        };
        let (state, brought, opened_for) = looks()?;
        let (extension, mark) = (brought.extension, brought.command.mark());
        let kept = state.extensions.get(extension.as_str());
        let kept = kept.ok_or_else(|| format!("{name} was removed from meh"))?;
        let servers = kept.service.as_ref().map(|its| its.host().to_owned());
        let account = ours_in(&kept.manifest)?.account;
        let hosts = account.iter().flat_map(|its| its.hosts());
        let hosts = hosts.filter(|host| Some(*host) != servers.as_deref());
        let hosts = hosts.map(str::to_owned).collect();
        let fetched = self.home().extensions().join(FETCHED);
        let folder = folder_of(&state, extension.as_str());
        let runs = self.0.commands.ready(&name, &brought, &fetched, &folder);
        let runs = runs.await?;
        let (_, now, now_opened_for) = looks()?;
        let is_the_same = now.extension == extension && now.command.mark() == mark;
        if !is_the_same || now_opened_for != opened_for {
            return Err(CHANGED.to_owned());
        }
        let program = runs.program.to_string_lossy().into_owned();
        let files = runs.files.to_string_lossy().into_owned();
        let desk = Arc::downgrade(&self.0);
        let leads = Leads {
            ask: AskThroughDoor {
                thread,
                extension,
                command: name.clone(),
                mark,
                opened_for,
                url: String::new(),
            },
            hosts,
            way: Box::new(move || Desk(desk.upgrade()?).way()),
            around,
        };
        let Opened { port, key } = door::open(leads, runs).await?;
        let filled_in = FilledIn {
            door: &format!("http://meh:{key}@127.0.0.1:{port}"),
            key: &key,
            files: &files,
        };
        Ok(Run {
            program,
            environment: brought.command.env(&filled_in),
            port,
            key,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    const ITS: &str = "#!/bin/sh\necho acme\n";

    async fn listens() -> (String, Arc<AtomicUsize>) {
        let asked = Arc::<AtomicUsize>::default();
        let counts = asked.clone();
        let router = axum::Router::new().fallback(async move || {
            counts.fetch_add(1, Ordering::SeqCst);
            ITS
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/acme", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        (url, asked)
    }

    fn brought(url: &str, sha256: String) -> Brought {
        let get = serde_json::json!({"linux-x64": {"url": "https://acme.dev/a", "sha256": sha256}});
        let command = serde_json::json!({"version": "1.2.3", "get": get});
        Brought {
            extension: "own:acme".parse().unwrap(),
            command: serde_json::from_value(command).unwrap(),
            download: Download {
                url: url.to_owned(),
                sha256,
            },
        }
    }

    fn sum() -> String {
        let sum = Sha256::digest(ITS);
        sum.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[tokio::test]
    async fn it_is_fetched_once_and_only_whats_right_is_kept() {
        let (all, (url, asked)) = (meh_testing::Folder::new(), listens().await);
        let commands = Commands::default();
        let ready = async |brought: &Brought| commands.ready("acme", brought, &all, "acme").await;
        let why = ready(&brought(&url, "0a".repeat(32))).await.err().unwrap();
        assert!(why.starts_with("couldn't get acme 1.2.3: "), "{why}");
        assert!(why.contains("doesn't match its checksum"), "{why}");
        assert_eq!(fs::read_dir(all.join("acme")).unwrap().count(), 0);
        let right = brought(&url, sum());
        let (one, two) = tokio::join!(ready(&right), ready(&right));
        let (one, two) = (one.unwrap(), two.unwrap());
        assert_eq!(one.program, two.program);
        assert_eq!(asked.load(Ordering::SeqCst), 2, "once for each hash");
        let said = std::process::Command::new(&one.program).output();
        assert_eq!(said.unwrap().stdout, b"acme\n");

        let elsewhere = all.join("elsewhere");
        fs::write(&elsewhere, "mine").unwrap();
        fs::remove_file(&one.program).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &one.program).unwrap();
        let again = ready(&right).await.unwrap();
        assert!(!again.program.is_symlink());
        assert_eq!(asked.load(Ordering::SeqCst), 3);
        assert_eq!(fs::read(&elsewhere).unwrap(), b"mine");
    }

    #[tokio::test]
    async fn each_run_has_an_empty_folder_that_goes_with_it() {
        let (all, (url, _)) = (meh_testing::Folder::new(), listens().await);
        let commands = Commands::default();
        let right = brought(&url, sum());
        let ready = async || commands.ready("acme", &right, &all, "acme").await.unwrap();
        let (one, two) = (ready().await, ready().await);
        assert_ne!(one.files, two.files);
        fs::write(one.files.join("kept"), "it").unwrap();
        assert_eq!(fs::read_dir(&two.files).unwrap().count(), 0);
        let left = all.join(FOR_ONE_RUN).join("left-by-a-crash");
        fs::create_dir(&left).unwrap();
        commands.remove_unused(&all, &BTreeSet::new()).unwrap();
        assert!(!left.exists());
        assert!(one.files.exists() && one.program.exists());
        let files = one.files.clone();
        drop(one);
        meh_testing::until(async || files.exists(), |is_there| !is_there).await;
        assert!(two.files.exists());
    }

    #[tokio::test]
    async fn what_was_replaced_or_isnt_used_goes_and_what_runs_stays() {
        let all = meh_testing::Folder::new();
        let commands = Commands::default();
        let roots = ["new", "old", "unused", "runs"].map(|name| all.join("acme.1").join(name));
        for root in &roots {
            fs::create_dir_all(root).unwrap();
            last_used::is_now(root).unwrap();
        }
        last_used::was_long_ago(&roots[2]);
        let runs = Runs::begins(roots[3].clone(), "acme", &all, &commands.running).unwrap();
        let wanted = ["new", "unused"].map(|name| ("acme.1".to_owned(), name.to_owned()));
        let wanted = BTreeSet::from(wanted);
        commands.remove_unused(&all, &wanted).unwrap();
        assert_eq!(
            roots.each_ref().map(|root| root.exists()),
            [true, false, false, true]
        );
        drop(runs);
        let is_over = async || commands.running.lock().unwrap().is_empty();
        meh_testing::until(is_over, |over| *over).await;
        commands.remove_unused(&all, &BTreeSet::new()).unwrap();
        assert_eq!(fs::read_dir(&all).unwrap().count(), 0);
    }
}
