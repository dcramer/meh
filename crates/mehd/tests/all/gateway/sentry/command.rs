use super::{super::change, *};
use crate::asks::Asks;
use crate::harness::network::{listen, without_the_internet};
use axum::body::Bytes;
use meh_link::api::{calls::GetConnectorCalls, settings::Change};
use mehd::{
    commands::{AskToRun, Run, door::hold},
    door::{AgentDoor, Door},
};
use std::{
    path::PathBuf,
    process::{Output, Stdio},
};
use tokio::io::{AsyncBufReadExt, BufReader};

const REAL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../agents/commands/sentry");
const PROGRAM: &str = "sentry-4.8.0-0ac44db107fe";

struct Runs {
    sentry: Sentry,
    remote: Remote,
    thread: ThreadId,
    door: Arc<Door>,
    folder: meh_testing::Folder,
}

impl Runs {
    async fn begins(program: PathBuf) -> Self {
        let sentry = Sentry::start().await;
        let elsewhere = Elsewhere {
            internet: sentry.internet(),
            apps: Apps {
                sentry: APP.to_owned(),
                ..Apps::default()
            },
            ..nowhere()
        };
        let remote = remote_in(Net::among(elsewhere).await).await;
        remote.net.works();
        remote.ready().await;
        let thread = remote.start("One").await;
        remote.signs_in_to(&sentry).await;
        let is_signed_in = async || remote.desk.state().drawn_for(SENTRY.parse().unwrap());
        meh_testing::until(is_signed_in, Option::is_some).await;
        let folder = meh_testing::Folder::new();
        let all = remote.desk.home().extensions().join("commands");
        let state = remote.desk.state();
        let its = match state.installation(SENTRY) {
            Some(its) => format!("meh_sentry.{its}"),
            None => "meh_sentry".to_owned(),
        };
        let root = all.join(its).join(PROGRAM);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::copy(program, root.join("sentry")).unwrap();
        let door = Door::new(&folder.join("run"), env!("CARGO_BIN_EXE_mehd").into());
        let desk = remote.desk.clone();
        let agent: AgentDoor = Arc::new(move |thread, method, params| {
            let desk = desk.clone();
            Box::pin(async move {
                assert_eq!(method, "command");
                let asked: AskToRun = serde_json::from_value(params).unwrap();
                Ok(json!(desk.run_command(thread, asked).await?))
            })
        });
        let owner = Arc::new(|_, _| Box::pin(async { Err("no".to_owned()) }) as _);
        door.clone().open(Some(agent), owner).await.unwrap();
        Self {
            sentry,
            remote,
            thread,
            door,
            folder,
        }
    }

    fn command(&self, args: &[&str], own: &[(&str, &str)]) -> tokio::process::Command {
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_mehd"));
        let own = own.iter().copied();
        command
            .args(["command", "sentry"])
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &*self.folder)
            .envs(own)
            .envs(self.door.environment(self.thread, None))
            .current_dir(&*self.folder)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        command
    }

    async fn says(&self, args: &[&str], own: &[(&str, &str)]) -> Output {
        meh_testing::soon(self.command(args, own).output())
            .await
            .unwrap()
    }
}

impl Runs {
    async fn asks_to_run(&self) -> Result<Run, String> {
        let asked = AskToRun {
            name: SENTRY.to_owned(),
            ..AskToRun::default()
        };
        self.remote.desk.run_command(self.thread, asked).await
    }

    async fn fine(&self, args: &[&str]) -> String {
        let said = self.says(args, &[]).await;
        let [out, error] = [said.stdout, said.stderr].map(|it| String::from_utf8(it).unwrap());
        assert!(said.status.success(), "{args:?}: {out}{error}");
        assert!(!format!("{out}{error}").contains("sentry-access"));
        out
    }

    async fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.fine(args).await).unwrap()
    }

    fn api<T>(&self, look: impl FnOnce(&mut api::Api) -> T) -> T {
        look(&mut self.sentry.seen.lock().unwrap().api)
    }

    async fn changed(&self) -> Vec<(String, Option<String>)> {
        let connector = whose();
        let asked = GetConnectorCalls {
            connector,
            most: 20,
        };
        let calls = self.remote.app.ask(asked).await.unwrap().calls.into_iter();
        calls
            .map(|it| (it.call.did.tool, it.call.did.error))
            .collect()
    }
}

async fn records_who_asks() -> (String, Arc<Mutex<Vec<String>>>) {
    let (listener, address) = listen().await;
    let asked = Arc::<Mutex<Vec<String>>>::default();
    let hears = asked.clone();
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut said = vec![0; 8 * 1024];
            let read = stream.read(&mut said).await.unwrap_or_default();
            let said = String::from_utf8_lossy(&said[..read]).into_owned();
            hears.lock().unwrap().push(said);
            let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\n\r\n").await;
        }
    });
    (format!("http://own:secret@{address}"), asked)
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn the_real_one_reads_changes_and_uploads_and_never_has_the_token() {
    without_the_internet(async {
        let runs = Runs::begins(REAL.into()).await;
        let organizations = runs.json(&["org", "list", "--json"]).await;
        assert_eq!(organizations[0]["slug"], "acme", "{organizations}");
        let projects = ["project", "list", "acme/", "--json", "--limit", "120"];
        let projects = runs.json(&projects).await;
        let projects = projects["data"].as_array().unwrap();
        assert_eq!(projects.len(), 120, "the next page is at sentry.io");
        let issues = ["issue", "list", "acme/shop-1", "--json", "--limit", "120"];
        let issues = runs.json(&issues).await;
        assert_eq!(issues["data"].as_array().unwrap().len(), 120);
        let asked = runs.api(|api| std::mem::take(&mut api.asked));
        let at = |host: &str| {
            asked
                .iter()
                .any(|it| it.starts_with(&format!("GET https://{host}/")))
        };
        assert!(at("sentry.io") && at("us.sentry.io"), "{asked:?}");
        assert_eq!(runs.changed().await, []);

        runs.fine(&["issue", "resolve", "SHOP-1-7"]).await;
        assert_eq!(runs.api(|api| api.resolved.clone()), [7].into());
        let one = runs
            .json(&["api", "/organizations/acme/issues/1007/"])
            .await;
        assert_eq!(one["status"], "resolved");
        let again = ["api", "/organizations/acme/issues/1007/", "-X", "PUT", "-F"];
        let again = [&again[..], &["status=unresolved"]].concat();
        runs.fine(&again).await;
        assert!(runs.api(|api| api.resolved.is_empty()));
        let refused = runs
            .says(&["api", "/organizations/acme/members/"], &[])
            .await;
        assert!(!refused.status.success());
        let refused = String::from_utf8(refused.stdout).unwrap();
        assert!(refused.contains("You do not have permission"), "{refused}");

        let built = runs.folder.join("dist");
        std::fs::create_dir(&built).unwrap();
        let line = |at: u32| format!("console.log({at}, {:?});\n", rand::random::<u128>());
        let code: String = (0..100_000).map(line).collect();
        std::fs::write(
            built.join("a.js"),
            format!("{code}//# sourceMappingURL=a.js.map"),
        )
        .unwrap();
        let map = json!({"version": 3, "sources": ["a.ts"], "sourcesContent": [code],
            "mappings": "AAAA", "names": []});
        std::fs::write(built.join("a.js.map"), map.to_string()).unwrap();
        let upload = [
            "sourcemap",
            "upload",
            "dist",
            "--org",
            "acme",
            "--project",
            "shop-1",
        ];
        runs.fine(&upload).await;
        let uploaded = runs.api(|api| api.uploaded.len());
        assert!(uploaded > 4, "it's more than one request: {uploaded}");

        let token = runs.fine(&["auth", "token"]).await;
        assert!(!runs.sentry.seen.lock().unwrap().challenge.is_empty());
        assert_eq!(token.trim().len(), 32, "{token}");
        let changed = runs.changed().await;
        let changed: Vec<_> = changed.iter().map(|(it, error)| (&**it, error)).collect();
        let organization = "us.sentry.io/api/0/organizations/acme";
        for (at, wanted) in [
            format!("POST {organization}/artifactbundle/assemble/"),
            format!("POST {organization}/chunk-upload/"),
            format!("POST {organization}/artifactbundle/assemble/"),
            format!("PUT {organization}/issues/1007/"),
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(changed[at], (&**wanted, &None), "{changed:?}");
        }
        assert_eq!(changed.len(), 4, "{changed:?}");
    });
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn somebodys_own_settings_dont_lead_the_real_one_past_the_door() {
    without_the_internet(async {
        let runs = Runs::begins(REAL.into()).await;
        let (proxy, asked) = records_who_asks().await;
        let own = "[auth]\ntoken=sntrys_own\n[defaults]\nurl=https://sentry.own.dev\norg=acme\n";
        std::fs::write(runs.folder.join(".sentryclirc"), own).unwrap();
        let own = [
            ("HTTP_PROXY", &*proxy),
            ("HTTPS_PROXY", &proxy),
            ("https_proxy", &proxy),
            ("ALL_PROXY", &proxy),
            ("NO_PROXY", "sentry.io,.sentry.io,127.0.0.1"),
            ("no_proxy", "*"),
            ("SENTRY_URL", "https://sentry.own.dev"),
            ("SENTRY_HOST", "https://sentry.own.dev"),
            ("SENTRY_AUTH_TOKEN", "sntrys_own"),
            ("SENTRY_TOKEN", "sntrys_own"),
            ("SENTRY_ORG", "acme"),
        ];
        let said = runs.says(&["project", "list", "--json"], &own).await;
        let out = String::from_utf8_lossy(&said.stdout);
        let error = String::from_utf8_lossy(&said.stderr);
        assert!(said.status.success(), "{out}{error}");
        assert!(out.contains("shop-1"), "{out}{error}");
        let asked = std::mem::take(&mut *asked.lock().unwrap());
        assert!(
            asked
                .iter()
                .all(|it| !it.contains(" sentry.io") && !it.contains("own.dev"))
        );
    });
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn the_real_one_gets_no_further_once_you_sign_out() {
    without_the_internet(async {
        let runs = Runs::begins(REAL.into()).await;
        let tail = ["log", "tail", "acme/shop-1", "--interval", "1"];
        let mut follows = runs.command(&tail, &[]);
        let follows = follows.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut follows = follows.spawn().unwrap();
        let logs = async || {
            runs.api(|api| {
                api.asked
                    .iter()
                    .filter(|it| it.contains("dataset=logs"))
                    .count()
            })
        };
        meh_testing::until(logs, |count| *count >= 2).await;
        let connector = whose();
        runs.remote.app.ask(SignOut { connector }).await.unwrap();
        let before = logs().await;
        let mut said = BufReader::new(follows.stderr.take().unwrap()).lines();
        let mut refused = 0;
        while refused < 2 {
            let line = meh_testing::soon(said.next_line()).await.unwrap();
            let line = line.expect("it goes on asking");
            refused += usize::from(line.contains("403 Forbidden"));
        }
        assert_eq!(logs().await, before, "none of it reached Sentry");
        let why = "Sentry is signed out in meh";
        let said = runs.says(&["org", "list"], &[]).await;
        assert!(!said.status.success());
        let error = String::from_utf8(said.stderr).unwrap();
        assert!(error.contains(why), "{error}");
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stream_goes_through_as_it_comes_and_ends_when_its_turned_off() {
    let runs = Runs::begins("/bin/true".into()).await;
    let run = runs.asks_to_run().await.unwrap();
    let (port, key) = (run.port, run.key.clone());
    let held = meh_telemetry::blocking(move || hold(port, &key))
        .await
        .unwrap()
        .unwrap();
    let door = run.environment["http_proxy"].clone();
    let http = tls::internet().proxy(reqwest::Proxy::http(door).unwrap());
    let http = http.build().unwrap();
    let asks = http
        .get(format!("http://us.sentry.io{}", api::STREAMS))
        .send();
    let mut answer = meh_testing::soon(asks).await.unwrap();
    assert_eq!(answer.status(), 200);
    let tell = runs.api(|api| api.streams.pop().unwrap());
    for said in ["data: 1\n\n", "data: 2\n\n"] {
        tell.send(Bytes::from(said)).unwrap();
        let heard = meh_testing::soon(answer.chunk()).await.unwrap();
        assert_eq!(heard.unwrap(), said);
    }
    let extension = SENTRY.to_owned();
    let on = false;
    change(
        &runs.remote.app,
        [Asks::Set(Change::TurnExtension { extension, on })],
    )
    .await;
    assert!(
        meh_testing::soon(answer.chunk()).await.is_err(),
        "it was cut"
    );
    meh_testing::until(async || tell.is_closed(), |closed| *closed).await;
    let asks = http.get("http://sentry.io/api/0/organizations/").send();
    let refused = meh_testing::soon(asks).await.unwrap();
    assert_eq!(refused.status(), 403);
    let why = refused.text().await.unwrap();
    assert!(why.contains("Sentry is turned off in meh"), "{why}");
    let why = runs.asks_to_run().await.unwrap_err();
    assert_eq!(why, "Sentry is turned off in meh");
    drop(held);
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn the_real_one_goes_on_where_it_said_and_leaves_nothing_behind() {
    without_the_internet(async {
        let runs = Runs::begins(REAL.into()).await;
        let list = "project list acme/ --json --limit 5 --fields slug";
        let list: Vec<_> = list.split(' ').collect();
        let one = runs.json(&list).await;
        let after = one["nextCursor"].as_str().unwrap();
        let two = runs.json(&[&list[..], &["-c", after]].concat()).await;
        assert_eq!(two["data"][0]["slug"], "shop-6", "{two}");
        let left = runs.remote.desk.home().extensions().join("commands/.runs");
        let left = async || std::fs::read_dir(&left).unwrap().count();
        meh_testing::until(left, |count| *count == 0).await;
    });
}
