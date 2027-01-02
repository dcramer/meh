use super::{
    super::commanding::{Commanding, fetched, streams_as_told},
    *,
};
use crate::harness::network::{listen, without_the_internet};
use axum::http::request::Parts;
use meh_link::{shared::ToolOwner, tls};
use meh_proto::extension::ours_in;
use mehd::commands::{AskToRun, proxy::connect_keepalive, shim};
use std::{
    io::Write as _,
    ops::Deref,
    path::Path,
    process::Stdio,
    task::{Context, Waker},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::TcpStream,
    sync::mpsc::UnboundedSender,
};

const GH: &str = "gh";
const GITHUB: &str = "github";
const STORAGE: &str = "objects.githubusercontent.com";
const LARGE: usize = 3 * 1024 * 1024;

#[derive(Default)]
pub struct Asked {
    all: Vec<(String, Option<String>)>,
    uploaded: Vec<Sent>,
    streams: Vec<UnboundedSender<Sent>>,
}

struct Runs {
    github: GitHub,
    its: Commanding,
    news: Stream<News>,
    index: Index,
}

impl Deref for Runs {
    type Target = Commanding;

    fn deref(&self) -> &Commanding {
        &self.its
    }
}

pub fn release() -> Value {
    let manifest = meh_bundle::package(GITHUB).manifest;
    let command = ours_in(&manifest).unwrap().commands.remove(GH).unwrap();
    let (github, version) = (command.github().unwrap(), command.version());
    let assets = github.files(version).map(|(_, name)| {
        let url = format!("https://github.com/cli/cli/releases/download/v{version}/{name}");
        let digest = format!("sha256:{}", "0a".repeat(32));
        json!({"name": name, "browser_download_url": url, "digest": digest})
    });
    json!({
        "tag_name": format!("v{version}"), "draft": false, "prerelease": false,
        "published_at": "2026-12-16T21:45:37Z", "assets": assets.collect::<Vec<_>>(),
    })
}

fn pull_request() -> Value {
    let mut pr = fresh(482);
    let more = json!({
        "baseRefName": "main", "isCrossRepository": false, "maintainerCanModify": false,
        "headRepository": {"id": "R1", "name": "api"}, "headRepositoryOwner": {"login": "acme"},
    });
    let more = more.as_object().unwrap().clone();
    pr.as_object_mut().unwrap().extend(more);
    pr
}

fn repository() -> Value {
    json!({"data": {"repository": {
        "id": "R1", "name": "api", "nameWithOwner": "acme/api", "owner": {"login": "acme"},
        "viewerPermission": "ADMIN", "defaultBranchRef": {"name": "main"}, "parent": null,
        "isPrivate": true, "hasIssuesEnabled": true, "hasWikiEnabled": false,
        "pullRequest": pull_request(), "pullRequests": {"nodes": [], "totalCount": 0},
    }}})
}

impl GitHub {
    pub(super) async fn answers_gh(&self, host: &str, about: &Parts, body: Sent) -> Response {
        let (method, path) = (&about.method, about.uri.path());
        let sent = about.headers.get("authorization");
        let sent = sent.map(|it| it.to_str().unwrap().to_owned());
        let asked = format!("{method} {}{path}", host.to_lowercase());
        self.set(|how| how.gh.all.push((asked, sent.clone())));
        if host == "github.com" && path.contains(".git/") {
            let (method, uri) = (method.clone(), about.uri.clone());
            return serve_git(
                Shared(self.clone()),
                method,
                uri,
                about.headers.clone(),
                body,
            )
            .await;
        }
        if !["api.github.com", "uploads.github.com"].contains(&host) {
            return wants_a_sign_in();
        }
        if sent.is_none() || !self.is_right(&about.headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let release = |rest: &str| format!("https://api.github.com/repos/acme/api/releases/{rest}");
        match (method, path) {
            (&Method::GET, "/") => ([("x-oauth-scopes", "repo, workflow")], "{}").into_response(),
            (&Method::GET, "/tells") => {
                let sent = sent.unwrap();
                let said = json!({"you": sent});
                ([("x-you-sent", sent)], Json(said)).into_response()
            }
            (&Method::GET, "/streams") => {
                let (tell, stream) = streams_as_told();
                self.set(|how| how.gh.streams.push(tell));
                stream
            }
            (&Method::POST, "/graphql") => {
                let asked: Value = serde_json::from_slice(&body).unwrap();
                let query = asked["query"].as_str().unwrap();
                let url = "https://github.com/acme/api/pull/482";
                let said = match query {
                    _ if query.contains("repository(") => repository(),
                    _ if query.contains("viewer") => json!({"data": {"viewer": {"login": "dana"}}}),
                    _ if query.contains("addComment") => json!({"data": {"addComment":
                        {"commentEdge": {"node": {"url": format!("{url}#issuecomment-1")}}}}}),
                    _ if query.contains("createPullRequest") => json!({"data": {
                        "createPullRequest": {"pullRequest": {"id": "PR_482", "url": url}}}}),
                    _ => json!({"data": {}}),
                };
                Json(said).into_response()
            }
            (&Method::GET, "/repos/acme/api/releases/tags/v1") => {
                let uploads = "https://uploads.github.com/repos/acme/api/releases/1/assets";
                Json(json!({
                    "id": 1, "tag_name": "v1", "url": release("1"),
                    "upload_url": format!("{uploads}{{?name,label}}"),
                    "assets": [{"name": "large.bin", "url": release("assets/1"), "size": LARGE}],
                }))
                .into_response()
            }
            (&Method::POST, "/repos/acme/api/releases/1/assets") => {
                self.set(|how| how.gh.uploaded.push(body));
                let said = json!({"name": "more.bin", "state": "uploaded"});
                (StatusCode::CREATED, Json(said)).into_response()
            }
            (&Method::GET, "/repos/acme/api/releases/assets/1") => {
                let to = format!("https://{STORAGE}/large.bin?signed=yes");
                (StatusCode::FOUND, [("location", to)]).into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }
}

impl Runs {
    async fn begins(program: PathBuf) -> Self {
        let github = GitHub::start().await;
        let remote = remote_in(github.net().await).await;
        remote.net.works();
        let (mut news, mut index) = remote.ready().await;
        sign_in(&github, &remote.app, &mut news, &mut index).await;
        let is_signed_in = async || {
            remote
                .local_device
                .state()
                .drawn_for(GITHUB.parse().unwrap())
        };
        meh_testing::until(is_signed_in, Option::is_some).await;
        let its = Commanding::begins(remote, GH, program, "gho-pretend-").await;
        Self {
            github,
            its,
            news,
            index,
        }
    }

    fn asked(&self) -> Vec<(String, Option<String>)> {
        let mut asked = vec![];
        self.github
            .set(|how| asked = std::mem::take(&mut how.gh.all));
        asked
    }

    fn brings_an_extension(&self, name: &str, script: &str) {
        let name = format!("gh-{name}");
        let folder = self.folder.join(".local/share/gh/extensions").join(&name);
        meh_testing::write_stub_script(&folder, &name, &format!("set -e\n{script}"));
    }

    fn finds(&self, text: &str) -> Vec<PathBuf> {
        files_with(&self.folder, text)
    }
}

async fn a_proxy_to(there: SocketAddr) -> (String, Arc<Mutex<Vec<String>>>) {
    let (listener, address) = listen().await;
    let asked = Arc::<Mutex<Vec<String>>>::default();
    let hears = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let hears = hears.clone();
            tokio::spawn(async move {
                let mut head = vec![];
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(client.read_u8().await?);
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let encrypted = head.strip_prefix("GET http://").map(|rest| {
                    let to = rest.split(' ').next().unwrap();
                    format!("HTTP/1.1 301 Moved\r\nLocation: https://{to}\r\n\r\n")
                });
                hears.lock().unwrap().push(head);
                if let Some(encrypted) = encrypted {
                    client.write_all(encrypted.as_bytes()).await?;
                    return Ok((0, 0));
                }
                let mut there = TcpStream::connect(there).await?;
                client.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await?;
                copy_bidirectional(&mut client, &mut there).await
            });
        }
    });
    (format!("http://{address}"), asked)
}

fn at_random(count: usize) -> Vec<u8> {
    let mut all = vec![0; count];
    rand::fill(&mut all[..]);
    all
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn the_real_one_reads_and_changes_what_you_can_and_never_has_the_token() {
    without_the_internet(async {
        let runs = Runs::begins(fetched(GH)).await;
        let key = runs.fine(&["auth", "token"]).await;
        assert_eq!(key.trim().len(), 32, "{key}");
        runs.fine(&["auth", "status"]).await;
        assert_eq!(runs.json(&["api", "user"]).await["login"], "dana");
        let told = runs.fine(&["api", "-i", "tells"]).await;
        assert!(told.contains("X-You-Sent"), "{told}");
        let (_, _, traced) = runs.tells(&["api", "tells"], &[("GH_DEBUG", "api")]).await;
        assert!(traced.contains("/tells"), "{traced}");

        let view = ["pr", "view", "482", "-R", "acme/api", "--json", "title"];
        assert_eq!(runs.json(&view).await["title"], "Fix it");
        let comment = ["pr", "comment", "482", "-R", "acme/api", "--body", "hi"];
        let said = runs.fine(&comment).await;
        assert!(said.contains("#issuecomment-1"), "{said}");
        let opens = "pr create -R acme/api --head meh/fix-it --base main --title Fix --body Why";
        let opens: Vec<_> = opens.split(' ').collect();
        let said = runs.fine(&opens).await;
        assert!(said.contains("/acme/api/pull/482"), "{said}");

        let large = at_random(LARGE);
        std::fs::write(runs.folder.join("more.bin"), &large).unwrap();
        let upload = ["release", "upload", "v1", "more.bin", "-R", "acme/api"];
        runs.fine(&upload).await;
        runs.github
            .set(|how| assert_eq!(how.gh.uploaded, [Sent::from(large)]));
        assert_eq!(runs.finds("gho-pretend-"), [""; 0].map(PathBuf::from));
        assert_eq!(runs.finds(key.trim()), [""; 0].map(PathBuf::from));
        assert!(!runs.folder.join(".cache").exists(), "it has its own");
        assert!(!runs.folder.join(".config/gh").exists(), "it has its own");
        runs.leaves_no_files_of_a_run().await;
    });
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn the_real_ones_git_clones_fetches_and_pushes_by_the_same_way() {
    without_the_internet(async {
        let runs = Runs::begins(fetched(GH)).await;
        let own = "[user]\n\tname = Dana\n\temail = dana@acme.dev\n\
                   [url \"git@github.com:\"]\n\tinsteadOf = https://github.com/\n\
                   \tpushInsteadOf = https://github.com/\n\
                   [credential]\n\thelper = store\n\
                   [http]\n\tproxy = http://127.0.0.1:9\n";
        std::fs::write(runs.folder.join(".gitconfig"), own).unwrap();
        runs.fine(&["repo", "clone", "acme/api"]).await;
        let clone = runs.folder.join("api");
        assert!(clone.join(".git").is_dir());
        std::fs::write(clone.join("large.bin"), at_random(LARGE)).unwrap();
        runs.brings_an_extension(
            "pushes",
            "cd api\ngit remote set-url origin \"$1\"\ngit switch -q -c \"$2\"\ngit add .\n\
             git commit -q --allow-empty -m \"$2\"\ngit push -q origin HEAD\ngit fetch -q origin\n\
             git config --show-origin --get-all user.name",
        );
        for (at, remote) in [
            "https://github.com/acme/api.git",
            "git@github.com:acme/api.git",
            "ssh://git@github.com/acme/api.git",
        ]
        .into_iter()
        .enumerate()
        {
            let branch = format!("from-{at}");
            let (went_well, out, error) = runs
                .tells(
                    &["pushes", remote, &branch],
                    &[("GIT_CONFIG_NOSYSTEM", "1")],
                )
                .await;
            assert!(went_well, "{remote}: {out}{error}");
            assert!(out.contains("Dana"), "{out}");
            let there = runs.github.repositories.join("acme/api.git");
            let there = git(&there, &format!("log -1 --format=%s {branch}"));
            assert_eq!(there.trim(), branch);
        }
        assert_eq!(runs.finds("gho-pretend-"), [""; 0].map(PathBuf::from));
        assert!(!runs.folder.join(".git-credentials").exists());
    });
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn nothing_bypasses_the_command_proxy_with_its_key() {
    without_the_internet(async {
        let runs = Runs::begins(fetched(GH)).await;
        let (proxy, went) = a_proxy_to(runs.github.site).await;
        let own = format!("[http]\n\tproxy = {proxy}\n\tsslVerify = false\n");
        std::fs::write(runs.folder.join(".gitconfig"), own).unwrap();
        let config = runs.folder.join("own");
        std::fs::create_dir(&config).unwrap();
        std::fs::write(
            config.join("hosts.yml"),
            "github.com:\n  oauth_token: own\n",
        )
        .unwrap();
        let own = [
            ("HTTP_PROXY", &*proxy),
            ("HTTPS_PROXY", &proxy),
            ("https_proxy", &proxy),
            ("ALL_PROXY", &proxy),
            ("NO_PROXY", "github.com,.github.com,127.0.0.1"),
            ("no_proxy", "*"),
            ("GITHUB_TOKEN", "own"),
            ("GH_TOKEN", "own"),
            ("GH_CONFIG_DIR", config.to_str().unwrap()),
        ];
        let (went_well, out, error) = runs.tells(&["api", "user"], &own).await;
        assert!(went_well && out.contains("dana"), "{out}{error}");
        let (_, key, _) = runs.tells(&["auth", "token"], &own).await;
        assert_ne!(key.trim(), "own");
        assert_eq!(
            went.lock().unwrap().len(),
            0,
            "all of it went to the command_proxy"
        );
        runs.asked();

        runs.brings_an_extension(
            "reads",
            "export GIT_TERMINAL_PROMPT=0\n\"$HOME/its-gh\" auth token\n\
             git -c credential.helper=\"!'$HOME/its-gh' auth git-credential\" ls-remote \"$1\"",
        );
        std::os::unix::fs::symlink(fetched(GH), runs.folder.join("its-gh")).unwrap();
        for (url, host) in [
            ("https://gist.github.com/1.git", "gist.github.com"),
            ("https://acme.ghe.com/acme/api.git", "acme.ghe.com"),
            ("https://dana@github.com/acme/web", "github.com"),
            ("https://GitHub.com/acme/web", "github.com"),
        ] {
            let (went_well, out, error) = runs.tells(&["reads", url], &[]).await;
            assert!(!went_well, "{out}");
            let asked = runs.asked();
            let its = |(at, sent): &(String, Option<String>)| {
                at.starts_with(&format!("GET {host}/")) && sent.as_deref().unwrap_or("").is_empty()
            };
            assert!(
                !asked.is_empty() && asked.iter().all(its),
                "{asked:?} {error}"
            );
        }

        let (own, went) = a_proxy_to(runs.github.site).await;
        let own = [("https_proxy", &*own)];
        let download = ["release", "download", "v1", "-R", "acme/api"];
        let (went_well, _, error) = runs.tells(&download, &own).await;
        assert!(
            !went_well && error.contains(STORAGE),
            "nobody trusts it here: {error}"
        );
        let went = std::mem::take(&mut *went.lock().unwrap());
        assert!(!went.is_empty());
        let to = format!("CONNECT {STORAGE}:443 ");
        assert!(went.iter().all(|it| it.starts_with(&to)), "{went:?}");
        assert!(
            runs.asked()
                .iter()
                .all(|(at, _)| at.contains(" api.github.com/"))
        );
        runs.leaves_no_files_of_a_run().await;
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn theirs_runs_only_while_mehs_has_no_sign_in() {
    let mut runs = Runs::begins("/usr/bin/true".into()).await;
    let app = runs.remote.app.clone();
    let folder = runs.folder.join("theirs");
    meh_testing::write_stub_script(&folder, GH, "");
    let local_device = runs.remote.local_device.clone();
    let has_ours = |path: &Path| {
        let its = local_device.commands_in(path.to_str().unwrap());
        its.join(GH).exists()
    };
    let none = runs.folder.join("none");
    meh_testing::until(async || has_ours(&folder), |ours| *ours).await;
    app.ask(SignOutOfGitHub {}).await.unwrap();
    meh_testing::until(async || has_ours(&folder), |ours| !ours).await;
    assert!(has_ours(&none), "it says where to sign in");
    sign_in(&runs.github, &app, &mut runs.news, &mut runs.index).await;
    meh_testing::until(async || has_ours(&folder), |ours| *ours).await;
}

#[test]
fn git_outside_a_run_signs_in_with_the_devices_own() {
    let folder = meh_testing::TestDir::new();
    let [ours, theirs] = ["ours", "theirs"].map(|name| folder.join(name));
    let mehd = Path::new(env!("CARGO_BIN_EXE_mehd"));
    shim::sync_shims(&ours, mehd, &[GH.to_owned()].into()).unwrap();
    let helper = "[credential \"https://github.com\"]\n\thelper = !gh auth git-credential\n";
    std::fs::write(folder.join(".gitconfig"), helper).unwrap();
    let asks = || {
        let path = format!("{}:/usr/bin:/bin", theirs.display());
        let mut git = std::process::Command::new("git")
            .args(["credential", "fill"])
            .env_clear()
            .env("PATH", shim::prepend_to_path(&ours, &path))
            .env("HOME", &*folder)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut asked = git.stdin.take().unwrap();
        asked
            .write_all(b"protocol=https\nhost=github.com\n\n")
            .unwrap();
        drop(asked);
        String::from_utf8(git.wait_with_output().unwrap().stdout).unwrap()
    };
    let says = "echo username=dana\necho \"password=$1-$2-$3\"";
    meh_testing::write_stub_script(&theirs, GH, says);
    let signed_in = asks();
    assert!(
        signed_in.contains("password=auth-git-credential-get\n"),
        "{signed_in}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn somebodys_own_git_settings_never_bypass_the_command_proxy() {
    let runs = Runs::begins("/usr/bin/true".into()).await;
    let run = runs.asks_to_run().await.unwrap();
    let (port, key) = (run.port, run.key.clone());
    let keepalive = meh_telemetry::blocking(move || connect_keepalive(port, &key));
    let _keepalive = keepalive.await.unwrap().unwrap();
    let files = PathBuf::from(&run.environment["GH_CONFIG_DIR"]);
    let ours = std::fs::read_to_string(files.join("gitconfig")).unwrap();
    let [devices, own] = ["devices", ".gitconfig"].map(|name| runs.folder.join(name));
    let ours = ours.replace("/etc/gitconfig", devices.to_str().unwrap());
    std::fs::write(files.join("gitconfig"), ours).unwrap();

    let (proxy, went) = a_proxy_to(runs.github.site).await;
    let by_theirs = |at: &str| format!("[http{at}]\n\tproxy = {proxy}\n");
    let instead = |to: &str, of: &str| {
        format!("[url \"{to}\"]\n\tinsteadOf = {of}\n\tpushInsteadOf = {of}\n")
    };
    let by_ssh = instead("git@github.com:", "https://github.com/");
    let at_all = by_theirs(" \"http://github.com/\"") + "\tproxyAuthMethod = negotiate\n";
    let at_acme = by_theirs(" \"http://github.com/acme/\"");
    let past_it = instead("https://github.com/acme/", "https://github.com/acme/");
    let helper = format!(
        "credential.helper=!printf 'username=x\\npassword={}\\n' #",
        run.key
    );
    let asks = async |theirs: &str, at: &Path| {
        let encrypted = format!("{}\tsslVerify = false\n{theirs}", by_theirs(""));
        for place in [&devices, &own] {
            std::fs::write(place, if place == at { &*encrypted } else { "" }).unwrap();
        }
        let mut asks = tokio::process::Command::new("git");
        asks.args([
            "-c",
            &helper,
            "ls-remote",
            "https://github.com/acme/api.git",
        ])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &*runs.folder)
        .env("GIT_TERMINAL_PROMPT", "0")
        .envs(&run.environment)
        .current_dir(&*runs.folder);
        let said = meh_testing::run_command(&mut asks).await;
        let went = std::mem::take(&mut *went.lock().unwrap());
        let error = String::from_utf8(said.stderr).unwrap();
        (said.status.success(), went, runs.asked(), error)
    };
    for at in [&devices, &own] {
        for theirs in [&at_all, &by_ssh, &format!("{at_all}{by_ssh}")] {
            let (went_well, went, asked, error) = asks(theirs, at).await;
            assert!(went_well && !asked.is_empty(), "{at:?} {theirs}: {error}");
            assert_eq!(went, [""; 0], "{at:?} {theirs}");
        }
        for theirs in [&at_acme, &past_it] {
            let (went_well, went, asked, error) = asks(theirs, at).await;
            assert!(!went_well && !went.is_empty(), "{at:?} {theirs}: {error}");
            assert!(!asked.is_empty(), "{at:?} {theirs}: {error}");
            let has_a_key = |sent: &Option<String>| sent.as_ref().is_some_and(|it| !it.is_empty());
            assert!(!asked.iter().any(|(_, sent)| has_a_key(sent)), "{asked:?}");
            assert!(
                went.iter().all(|it| !it.contains("uthorization")),
                "{went:?}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_is_cut_off_once_it_may_not_any_more() {
    let mut runs = Runs::begins("/usr/bin/true".into()).await;
    let app = runs.remote.app.clone();
    let device = runs.remote.worker;
    let extension = || GITHUB.to_owned();
    let turned = |on| {
        Asks::Set(Change::TurnExtension {
            extension: extension(),
            on,
        })
    };
    let project = runs.remote.project;
    let used_here = |on| {
        let whose = ToolOwner::Extension(GITHUB.parse().unwrap());
        [Asks::Set(Change::UseInProject { whose, project, on })]
    };
    for (what, why) in [
        ("off", "GitHub was removed from meh"),
        ("project", "gh is turned off for this project"),
        ("out", "GitHub is signed out in meh"),
        ("gone", ""),
    ] {
        let run = runs.asks_to_run().await.unwrap();
        let (port, key) = (run.port, run.key.clone());
        let keepalive = meh_telemetry::blocking(move || connect_keepalive(port, &key));
        let keepalive = keepalive.await.unwrap().unwrap();
        let socket = PathBuf::from(&run.environment["GH_CONFIG_DIR"]);
        let socket = socket.parent().unwrap().join("door");
        let http = tls::internet().unix_socket(socket).build().unwrap();
        let asks = |path: &str| {
            http.get(format!("http://api.github.com{path}"))
                .header("authorization", format!("token {}", run.key))
                .send()
        };
        let changes = http.put("http://api.github.com/made-up");
        let changes = changes.header("authorization", format!("token {}", run.key));
        assert_eq!(changes.send().await.unwrap().status(), 404, "{what}");
        let mut answer = meh_testing::soon(asks("/streams")).await.unwrap();
        assert_eq!(answer.status(), 200, "{what}");
        let mut tell = None;
        runs.github.set(|how| tell = how.gh.streams.pop());
        let tell = tell.unwrap();
        tell.send(Sent::from("one")).unwrap();
        let heard = meh_testing::soon(answer.chunk()).await.unwrap();
        assert_eq!(heard.unwrap(), "one");
        match what {
            "off" => change(&app, [turned(false)]).await,
            "project" => change(&app, used_here(false)).await,
            "out" => drop(app.ask(SignOutOfGitHub {}).await.unwrap()),
            _ => change(&app, [Asks::RemoveDevice(device)]).await,
        }
        let cut = meh_testing::soon(answer.chunk()).await;
        assert!(cut.is_err(), "{what}: {cut:?}");
        meh_testing::until(async || tell.is_closed(), |closed| *closed).await;
        runs.asked();
        let refused = meh_testing::soon(asks("/user")).await.unwrap();
        assert!(!refused.status().is_success(), "{what}");
        let said = refused.text().await.unwrap();
        assert!(said.contains(why), "{what}: {said}");
        assert_eq!(runs.asked(), [], "{what}: none of it reached GitHub");
        drop(keepalive);
        if what == "gone" {
            return;
        }
        let may_not = async || runs.asks_to_run().await.err();
        let refused = meh_testing::until(may_not, Option::is_some).await;
        assert!(refused.unwrap().contains(why), "{what}");
        match what {
            "off" => {
                change(&app, [turned(true)]).await;
                sign_in(&runs.github, &app, &mut runs.news, &mut runs.index).await;
            }
            "project" => change(&app, used_here(true)).await,
            _ => sign_in(&runs.github, &app, &mut runs.news, &mut runs.index).await,
        }
        let may = async || {
            runs.is_fetched().await;
            runs.asks_to_run().await.is_ok()
        };
        meh_testing::until(may, |may| *may).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_asked_for_while_meh_restarts_runs_once_it_is_ready() {
    let runs = Runs::begins("/usr/bin/true".into()).await;
    let Commanding { remote, thread, .. } = &runs.its;
    remote.goes().await;
    let restarted = remote.net.local_device(remote.worker, "gpu-01");
    let asked = AskToRun {
        name: GH.to_owned(),
        ..AskToRun::default()
    };
    let mut run = Box::pin(restarted.run_command(*thread, asked));
    let early = run.as_mut().poll(&mut Context::from_waker(Waker::noop()));
    assert!(early.is_pending(), "{early:?}");
    link_to(&remote.client, &restarted);
    let run = meh_testing::soon(run).await.unwrap();
    assert!(run.is_some(), "it's on in this project");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_in_a_group_has_no_gh_until_its_turned_on_there() {
    let runs = Runs::begins("/usr/bin/true".into()).await;
    let local_device = &runs.remote.local_device;
    let has_it = async || {
        local_device.commands_in("/usr/bin");
        local_device.home().extensions().join("bin/gh").exists()
    };
    meh_testing::until(has_it, |has_it| *has_it).await;
    let theirs = runs.folder.join("theirs");
    meh_testing::write_stub_script(&theirs, GH, "echo \"its own $1\"");

    let app = &runs.remote.app;
    let moves_to = async |group: &str| {
        let moved = [
            Grouped::Device(runs.remote.worker),
            Grouped::Project(runs.remote.project),
        ];
        let moved = moved.map(|of| {
            let group = Some(group.to_owned());
            Asks::Set(Change::Group { of, group })
        });
        change(app, moved).await;
        let project = runs.remote.project;
        let there = async || local_device.state().projects[&project].group.clone();
        meh_testing::until(there, |there| there.as_deref() == Some(group)).await;
    };
    moves_to("Work").await;
    meh_testing::until(has_it, |has_it| !has_it).await;
    let (went_well, out, _) = runs
        .tells(&["there"], &[("PATH", theirs.to_str().unwrap())])
        .await;
    assert!(went_well && out == "its own there\n", "{out}");
    let (went_well, _, error) = runs.tells(&["there"], &[]).await;
    assert!(!went_well && error.contains("turned off for this project"));

    let whose = ToolOwner::Extension(GITHUB.parse().unwrap());
    let state = &runs.remote.net.gateway.index().state;
    let from = state.used_in(whose).unwrap().clone();
    let mut used_in = from.clone();
    used_in.turn_group("Work", true);
    let turned_on = Change::UseIn {
        whose,
        from,
        used_in,
    };
    change(app, [Asks::Set(turned_on)]).await;
    meh_testing::until(has_it, |has_it| *has_it).await;
    moves_to("Home").await;
    meh_testing::until(has_it, |has_it| !has_it).await;
    moves_to("Work").await;
    meh_testing::until(has_it, |has_it| *has_it).await;
}
