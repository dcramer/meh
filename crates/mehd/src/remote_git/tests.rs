use super::*;
use crate::{
    git::git,
    repository::{
        clone, fetch,
        fixture::{commit, give_identity},
    },
};
use axum::{
    Router,
    body::Bytes,
    extract::State as Shared,
    http::{HeaderMap, HeaderName, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use meh_daemon_common::git_credentials::Credential;
use meh_testing::{GitQuery, GitServer, TestDir};
use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
};
use tokio::net::TcpListener;

const GIVES: &str = "!f() { echo username=dana; echo password=its-secret; }; f";
const FAILS: &str = "!exit 1; :";
const HANGS: &str = "!f() { sleep 600; }; f";
const DANA: (&str, &str) = ("dana", "its-secret");
const MEH: (&str, &str) = ("meh", "its-key");
const NOT_YET: Duration = Duration::from_millis(300);

struct Door {
    root: PathBuf,
    at: String,
    lets_in: Mutex<Option<String>>,
    asked: Mutex<Vec<String>>,
    is_read_only: AtomicBool,
}

impl Door {
    async fn opens(root: &Path, to: (&str, &str)) -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let door = Arc::new(Self {
            root: root.to_owned(),
            at: format!("http://{}", listener.local_addr().unwrap()),
            lets_in: Mutex::new(Some(Credential::new(to.0, to.1).authorization())),
            asked: Mutex::default(),
            is_read_only: AtomicBool::new(false),
        });
        let router = Router::new().fallback(answers).with_state(door.clone());
        tokio::spawn(async move { axum::serve(listener, router).await });
        door
    }

    fn closes(&self) {
        *self.lets_in.lock().unwrap() = None;
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }
}

async fn answers(
    Shared(door): Shared<Arc<Door>>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    door.asked.lock().unwrap().push(format!("{method} {uri}"));
    let sent = headers.get("authorization").map(|it| it.to_str().unwrap());
    let Some(lets_in) = door.lets_in.lock().unwrap().clone() else {
        return (StatusCode::FORBIDDEN, "nobody gets in").into_response();
    };
    if sent != Some(&*lets_in) {
        let asks = [("www-authenticate", "Basic realm=\"GitHub\"")];
        return (StatusCode::UNAUTHORIZED, asks).into_response();
    }
    let is_push = uri.to_string().contains("receive-pack");
    if is_push && door.is_read_only.load(SeqCst) {
        return (StatusCode::FORBIDDEN, "you may only read this").into_response();
    }
    let header = |name: &str| {
        let value = headers.get(name).map(|value| value.to_str().unwrap());
        value.unwrap_or_default().to_owned()
    };
    let reply = GitServer::of(&*door.root).answer(GitQuery {
        method: method.as_str(),
        path: uri.path(),
        query: uri.query().unwrap_or_default(),
        header: &header,
        body: body.to_vec(),
    });
    let status = StatusCode::from_u16(reply.status).unwrap();
    let headers = reply.headers.iter().map(|(name, value)| {
        let name: HeaderName = name.parse().unwrap();
        (name, value.parse().unwrap())
    });
    let headers: HeaderMap = headers.collect();
    (status, headers, reply.body).into_response()
}

struct Remote {
    folder: TestDir,
    github: Arc<Door>,
    gateway: Arc<Door>,
    proxy: GitProxy,
}

impl Remote {
    async fn new() -> Self {
        let folder = TestDir::new();
        let there = folder.join("there");
        GitServer::of(&there).commit("acme/api", &[]);
        let github = Door::opens(&there, DANA).await;
        let gateway = Door::opens(&there, MEH).await;
        let url = format!("{}/acme/api.git", github.at);
        let proxy = GitProxy::pretend(&gateway.at, MEH.1, &url, "acme/api");
        Self {
            folder,
            github,
            gateway,
            proxy,
        }
    }

    fn url(&self) -> String {
        format!("{}/acme/api.git", self.github.at)
    }

    fn there(&self) -> PathBuf {
        self.folder.join("there/acme/api.git")
    }

    fn checkout(&self, helper: &str) -> PathBuf {
        let repo = self.folder.join("repo");
        let there = self.there();
        git(
            &self.folder,
            ["clone", "-q", there.to_str().unwrap(), "repo"],
        )
        .unwrap();
        git(&repo, ["remote", "set-url", "origin", &self.url()]).unwrap();
        git(&repo, ["config", "credential.helper", helper]).unwrap();
        give_identity(&repo);
        repo
    }

    fn work(&self, helper: &str) -> PathBuf {
        let repo = self.checkout(helper);
        git(&repo, ["switch", "-q", "-c", "meh/x"]).unwrap();
        commit(&repo, "one");
        let hook = repo.join(".git/hooks/pre-push");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        fs::write(&hook, "#!/bin/sh\necho ran >> hooked\n[ ! -e refuses ]\n").unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        repo
    }

    fn pushes(&self, repo: &Path) -> Result<PushedWith> {
        push(repo, "meh/x:meh/x", Some(&self.proxy))
    }

    fn new_there(&self) -> PushedWith {
        PushedWith::TheComputersGit {
            new_at: vec![self.url()],
        }
    }

    fn refs(&self) -> String {
        git(&self.there(), ["for-each-ref", "--format=%(refname)"]).unwrap()
    }

    fn sent(&self) -> [usize; 2] {
        [&self.github, &self.gateway].map(|door| {
            let asked = door.asked();
            let sent = asked.iter().filter(|it| it.starts_with("POST"));
            sent.filter(|it| it.contains("receive-pack")).count()
        })
    }

    fn asked(&self) -> (usize, usize) {
        (self.github.asked().len(), self.gateway.asked().len())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_computers_git_goes_first_and_is_enough() {
    let remote = Remote::new().await;
    let repo = remote.checkout(GIVES);
    fetch(&repo, Some(&remote.proxy)).unwrap();
    let (github, gateway) = remote.asked();
    assert!(github > 0 && gateway == 0, "{github} {gateway}");
}

#[tokio::test(flavor = "multi_thread")]
async fn mehs_sign_in_goes_second_and_is_remembered_until_it_fails() {
    let remote = Remote::new().await;
    let repo = remote.checkout(FAILS);
    fetch(&repo, Some(&remote.proxy)).unwrap();
    let (github, gateway) = remote.asked();
    assert!(github > 0 && gateway > 0, "{github} {gateway}");
    fetch(&repo, Some(&remote.proxy)).unwrap();
    assert_eq!(remote.asked().0, 0, "it's known that the computer can't");

    git(&repo, ["config", "credential.helper", GIVES]).unwrap();
    remote.gateway.closes();
    fetch(&repo, Some(&remote.proxy)).unwrap();
    assert!(remote.asked().0 > 0);
    fetch(&repo, Some(&remote.proxy)).unwrap();
    assert_eq!(remote.asked().1, 0, "the computer goes first again");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fetch_waits_once_for_a_helper_that_hangs() {
    let remote = Remote::new().await;
    let repo = remote.checkout(HANGS);
    let args = ["fetch", "--quiet", "origin"];
    let read = Read {
        dir: &repo,
        remote: "origin",
        clones_to: None,
        limit: None,
    };
    let reads = || read.run_probing_within(NOT_YET, &args, Some(&remote.proxy));
    reads().unwrap();
    remote.asked();
    reads().unwrap();
    assert_eq!(remote.asked().0, 0);
    remote.gateway.closes();
    let why = reads().unwrap_err().to_string();
    assert!(
        why.starts_with(NO_ANSWER) && why.ends_with("nobody gets in"),
        "{why}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_hangs_ends_a_read_also_without_a_sign_in_to_fall_back_on() {
    let remote = Remote::new().await;
    let repo = remote.checkout(HANGS);
    let read = Read {
        dir: &repo,
        remote: "origin",
        clones_to: None,
        limit: None,
    };
    let args = ["fetch", "--quiet", "origin"];
    let why = read.run_probing_within(NOT_YET, &args, None).unwrap_err();
    assert_eq!(why.to_string(), NO_ANSWER);
    assert!(says_what_to_do(&why));
    assert!(remote.asked().0 <= 1, "only the probe ran");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_sign_in_gives_its_reason_and_not_an_address_only_meh_knows() {
    let remote = Remote::new().await;
    let repo = remote.checkout(FAILS);
    remote.gateway.closes();
    let why = fetch(&repo, Some(&remote.proxy)).unwrap_err().to_string();
    let ends = "\nmeh's GitHub sign-in also failed to authenticate: nobody gets in";
    assert_eq!(why, format!("{NO_SIGN_IN}{ends}"));
    let alone = format!(
        "fatal: unable to access '{}/acme/api.git/': down",
        remote.gateway.at
    );
    let alone = without_its_address(GitError::Git(alone), &remote.proxy).to_string();
    assert_eq!(
        alone,
        "fatal: unable to access 'https://github.com/acme/api.git/': down"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clone_gets_in_with_whatever_works_and_says_why_if_nothing_does() {
    let remote = Remote::new().await;
    let to = remote.folder.join("clone");
    clone(&remote.url(), &to, Some(&remote.proxy)).unwrap();
    let origin = git(&to, ["config", "remote.origin.url"]).unwrap();
    assert_eq!(origin, remote.url());
    let (github, gateway) = remote.asked();
    assert!(github > 0 && gateway > 0, "{github} {gateway}");
    let config = fs::read_to_string(to.join(".git/config")).unwrap();
    assert!(!config.contains(MEH.1) && !config.contains(&remote.gateway.at));

    remote.gateway.closes();
    let to = remote.folder.join("another");
    let failed = clone(&remote.url(), &to, Some(&remote.proxy));
    let why = failed.unwrap_err().to_string();
    assert!(why.starts_with(NO_SIGN_IN), "{why}");
    let (_, sign_in) = why.split_once("meh's GitHub sign-in").unwrap();
    assert!(sign_in.contains("nobody gets in"), "{why}");
    assert!(!to.exists() && !why.contains(MEH.1));

    remote.asked();
    let open = remote.there();
    clone(open.to_str().unwrap(), &to, Some(&remote.proxy)).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_sandbox_reads_is_never_read_with_the_computers_git() {
    let mut remote = Remote::new().await;
    remote.proxy.used = ProxyUse::to_read(true);
    let repo = remote.checkout(GIVES);
    fetch(&repo, Some(&remote.proxy)).unwrap();
    remote.gateway.closes();
    fetch(&repo, Some(&remote.proxy)).unwrap_err();
    assert_eq!(remote.asked().0, 0);
}

#[test]
fn ssh_never_asks_anything() {
    for (command, becomes) in [
        ("ssh", Some("ssh -o BatchMode=yes")),
        (
            "/usr/bin/ssh -i key -o BatchMode=no",
            Some("/usr/bin/ssh -o BatchMode=yes -i key -o BatchMode=no"),
        ),
        ("ssh.exe -v", Some("ssh.exe -o BatchMode=yes -v")),
        ("plink -batch", None),
        ("KEY=1 ssh", None),
        ("'my ssh' -v", None),
        ("'/usr/bin/ssh'x", None),
        ("'/usr/bin/ssh", None),
        (
            "\"/mnt/c/Program Files/OpenSSH/SSH.exe\" -v",
            Some("\"/mnt/c/Program Files/OpenSSH/SSH.exe\" -o BatchMode=yes -v"),
        ),
    ] {
        assert_eq!(in_batch_mode(command).as_deref(), becomes, "{command}");
    }
    let named = |command: Option<&str>, program: Option<&str>| {
        ssh_command(command.map(str::to_owned), program.map(str::to_owned))
    };
    let own = named(None, Some("/a b/ssh")).unwrap();
    assert_eq!(own, "'/a b/ssh' -o BatchMode=yes");
    assert_eq!(named(None, Some("/bin/plink")), None);
    let own = named(Some("ssh -v"), Some("/bin/plink")).unwrap();
    assert_eq!(own, "ssh -o BatchMode=yes -v");
}

#[test]
fn a_missing_sign_in_reads_the_same_whatever_git_calls_it() {
    let before =
        "fatal: could not read Username for 'https://github.com': terminal prompts disabled";
    for said in [
        before.to_owned(),
        "fatal: unable to get password from user".to_owned(),
        format!("a helper's words\n{before}\nfatal: unable to get password from user"),
    ] {
        let why = said_by_git(GitError::Git(said)).to_string();
        assert_eq!(why, NO_SIGN_IN);
    }
}

#[test]
fn who_has_no_sign_in_hears_where_to_get_one() {
    let folder = TestDir::new();
    let missing = || {
        said_by_git(GitError::Git(
            "fatal: unable to get password from user".into(),
        ))
    };
    let toward = |url: &str| Toward::Url(url.to_owned());
    for (url, says) in [
        ("https://github.com/acme/api.git", NO_SIGN_IN_ANYWHERE),
        ("https://git.acme.dev/api.git", NO_SIGN_IN),
    ] {
        let error = or_in_meh(missing(), &folder, &toward(url));
        assert_eq!(error.to_string(), says);
        assert!(says_what_to_do(&error));
        assert!(!says_what_to_do(&neither(says, &missing())));
    }
    let other = GitError::Git("fatal: repository not found".into());
    let other = or_in_meh(other, &folder, &toward("https://github.com/acme/api"));
    assert_eq!(other.to_string(), "fatal: repository not found");
    assert!(!says_what_to_do(&other));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clone_without_a_sign_in_doesnt_ask_if_the_device_has_access() {
    let remote = Remote::new().await;
    let to = remote.folder.join("clone");
    let why = crate::local_device::clones::clone(&remote.url(), &to, None);
    assert_eq!(why.unwrap_err(), NO_SIGN_IN);
    remote.github.closes();
    let why = crate::local_device::clones::clone(&remote.url(), &to, None).unwrap_err();
    assert!(why.contains("nobody gets in"), "{why}");
    assert!(
        why.ends_with("Does this device have access to it?"),
        "{why}"
    );
}

fn has_settings(folder: &Path, everywhere: &str, at_work: &str) {
    let [all, work] = ["settings", "work-settings"].map(|name| folder.join(name));
    fs::write(&work, at_work).unwrap();
    let (at, path) = (folder.display(), work.display());
    let includes = format!("[includeIf \"gitdir:{at}/work/\"]\npath = {path}\n");
    fs::write(&all, format!("{everywhere}\n{includes}")).unwrap();
    unsafe { env::set_var("GIT_CONFIG_GLOBAL", all) };
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clone_is_probed_with_the_settings_of_the_folder_it_goes_to() {
    let folder = TestDir::new();
    has_settings(
        &folder,
        &format!("[credential]\nhelper = \"{GIVES}\""),
        "[credential]\nhelper =\nhelper = \"!sleep 600; :\"\n",
    );
    let remote = Remote::new().await;
    let clones = |to: &Path| {
        let (to, url) = (to.to_owned(), remote.url());
        let args = [
            "clone".as_ref(),
            "--quiet".as_ref(),
            url.as_ref(),
            to.as_os_str(),
        ];
        let read = Read {
            dir: Path::new("/"),
            remote: &url,
            clones_to: Some(&to),
            limit: None,
        };
        read.run_probing_within(NOT_YET, &args, Some(&remote.proxy))
    };
    clones(&folder.join("work/api")).unwrap();
    assert!(remote.asked().1 > 0, "that folder's helper hangs");
    let elsewhere = Read {
        dir: Path::new("/"),
        remote: &remote.url(),
        clones_to: Some(&folder.join("other")),
        limit: None,
    };
    let args = ["ls-remote", &remote.url()];
    elsewhere.run(&args, Some(&remote.proxy)).unwrap();
    assert_eq!(remote.asked().1, 0);
    assert!(!folder.join("other").exists());
}

#[test]
fn a_clone_over_ssh_keeps_the_key_of_the_folder_it_goes_to() {
    let folder = TestDir::new();
    GitServer::of(folder.join("there")).commit("acme/api", &[]);
    let ssh = folder.join("ssh");
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> '{0}/asked'\nfor what; do :; done\ncd '{0}/there' && eval \"$what\"\n",
        folder.display()
    );
    fs::write(&ssh, script).unwrap();
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o755)).unwrap();
    let command = format!("[core]\nsshCommand = '{}' -i work\n", ssh.display());
    has_settings(&folder, "", &command);
    clone(
        "git@github.com:acme/api.git",
        &folder.join("work/api"),
        None,
    )
    .unwrap();
    let asked = fs::read_to_string(folder.join("asked")).unwrap();
    assert!(asked.starts_with("-o BatchMode=yes -i work"), "{asked}");
}

#[tokio::test(flavor = "multi_thread")]
async fn whats_said_of_a_failed_read_is_gits_and_not_a_helpers() {
    let remote = Remote::new().await;
    let repo = remote.checkout("!echo its-secret >&2; exit 1; :");
    remote.gateway.closes();
    let why = fetch(&repo, Some(&remote.proxy)).unwrap_err().to_string();
    assert!(why.contains(NO_SIGN_IN), "{why}");
    assert!(why.contains("nobody gets in"), "{why}");
    assert!(!why.contains("its-secret"), "{why}");
    let quits = "!echo quit=true; : its-secret; :";
    git(&repo, ["config", "credential.helper", quits]).unwrap();
    let why = fetch(&repo, Some(&remote.proxy)).unwrap_err().to_string();
    assert!(
        why.contains("a credential helper told git to quit"),
        "{why}"
    );
    assert!(!why.contains("its-secret"), "{why}");
    let quiet = without_traces(git::command());
    let set = |name: &str| {
        quiet
            .get_envs()
            .any(|(its, to)| its == name && to == Some("0".as_ref()))
    };
    assert!(set("GIT_TRACE") && set("GIT_TRACE2_EVENT") && set("GIT_TRACE_CURL"));
}

#[test]
fn a_push_is_new_only_where_something_changed() {
    let said = "a hook\nTo first\n=\ta:a\t[up to date]\nTo second\n*\ta:a\t[new branch]\n\
                To third\n \ta:a\t1..2\nDone\n";
    assert_eq!(new_at(said), ["second", "third"]);
}

fn hooked(repo: &Path) -> usize {
    let ran = fs::read_to_string(repo.join("hooked"));
    let count = ran.map_or(0, |ran| ran.lines().count());
    let _ = fs::remove_file(repo.join("hooked"));
    count
}

#[tokio::test(flavor = "multi_thread")]
async fn a_push_is_sent_once_with_the_computers_git_and_only_that_branch() {
    let remote = Remote::new().await;
    let repo = remote.work(GIVES);
    git(&repo, ["config", "push.followTags", "true"]).unwrap();
    git(&repo, ["tag", "-a", "v1", "-m", "v1"]).unwrap();
    assert_eq!(remote.pushes(&repo).unwrap(), remote.new_there());
    assert_eq!((remote.sent(), hooked(&repo)), ([1, 0], 1));
    assert_eq!(remote.refs(), "refs/heads/main\nrefs/heads/meh/x");
    git(&repo, ["update-ref", "-d", "refs/remotes/origin/meh/x"]).unwrap();
    assert_eq!(
        remote.pushes(&repo).unwrap(),
        PushedWith::TheComputersGit { new_at: vec![] }
    );
    git(
        &repo,
        [
            "config",
            "remote.origin.fetch",
            "+refs/heads/main:refs/remotes/origin/main",
        ],
    )
    .unwrap();
    commit(&repo, "two");
    assert_eq!(remote.pushes(&repo).unwrap(), remote.new_there());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_push_goes_through_meh_only_if_the_computer_has_no_access() {
    let remote = Remote::new().await;
    let repo = remote.work(FAILS);
    assert_eq!(remote.pushes(&repo).unwrap(), PushedWith::SignIn);
    assert_eq!((remote.sent(), hooked(&repo)), ([0, 1], 1));

    git(&repo, ["config", "credential.helper", GIVES]).unwrap();
    remote.github.is_read_only.store(true, SeqCst);
    commit(&repo, "two");
    assert_eq!(remote.pushes(&repo).unwrap(), PushedWith::SignIn);
    assert_eq!((remote.sent(), hooked(&repo)), ([0, 1], 1));

    remote.github.is_read_only.store(false, SeqCst);
    git(&repo, ["config", "credential.helper", FAILS]).unwrap();
    let why = push(&repo, "meh/x:meh/x", None).unwrap_err().to_string();
    assert!(why.contains(NO_SIGN_IN), "{why}");
    git(&repo, ["config", "credential.helper", GIVES]).unwrap();
    remote.github.is_read_only.store(true, SeqCst);

    commit(&repo, "three");
    remote.gateway.closes();
    let why = remote.pushes(&repo).unwrap_err().to_string();
    let (computer, sign_in) = why.split_once("meh's GitHub sign-in").unwrap();
    assert!(computer.contains("you may only read this"), "{why}");
    assert!(sign_in.contains("nobody gets in"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_push_thats_refused_for_another_reason_is_never_tried_again() {
    let remote = Remote::new().await;
    let repo = remote.work(GIVES);
    fs::write(repo.join("refuses"), "").unwrap();
    let why = remote.pushes(&repo).unwrap_err().to_string();
    assert!(!why.contains("meh's GitHub sign-in"), "{why}");
    assert_eq!((remote.sent(), hooked(&repo)), ([0, 0], 1), "its hook");
    fs::remove_file(repo.join("refuses")).unwrap();

    let rule = remote.there().join("hooks/pre-receive");
    fs::create_dir_all(rule.parent().unwrap()).unwrap();
    fs::write(&rule, "#!/bin/sh\necho a rule says no\nexit 1\n").unwrap();
    fs::set_permissions(&rule, fs::Permissions::from_mode(0o755)).unwrap();
    let why = remote.pushes(&repo).unwrap_err().to_string();
    assert!(why.contains("a rule says no"), "{why}");
    assert_eq!((remote.sent(), hooked(&repo)), ([1, 0], 1), "a ruleset");
    fs::remove_file(&rule).unwrap();

    remote.pushes(&repo).unwrap();
    git(
        &repo,
        ["commit", "-q", "--amend", "--allow-empty", "-m", "again"],
    )
    .unwrap();
    remote.asked();
    let why = remote.pushes(&repo).unwrap_err().to_string();
    assert!(why.contains("(non-fast-forward)"), "{why}");
    assert_eq!(remote.asked().1, 0, "older commits");
    assert_eq!(remote.sent(), [0, 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_push_gives_up_a_helper_that_hangs() {
    let remote = Remote::new().await;
    let repo = remote.work(HANGS);
    let pushed = push_probing_within(NOT_YET, &repo, "meh/x:meh/x", Some(&remote.proxy));
    assert_eq!(pushed.unwrap(), PushedWith::SignIn);
    hooked(&repo);
    commit(&repo, "two");
    let pushed = push_probing_within(NOT_YET, &repo, "meh/x:meh/x", None);
    assert_eq!(pushed.unwrap_err().to_string(), NO_ANSWER);
    assert_eq!(hooked(&repo), 0, "the real push never began");
}
