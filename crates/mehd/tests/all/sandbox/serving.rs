use super::{Owner, grounds, may_make_one, runners};
use meh_proto::id::ProfileId;
use meh_proto::id::ThreadId;
use mehd::{
    adapter::Reply,
    habitat::Lodging,
    habitat::sandbox::{
        Grounds, InRoom, Landlord,
        door::{Keeper, Lodger, Refused},
        room::Room,
    },
    home::Home,
    internet::Internet,
    runner::{ScriptKind, StartScript, client::Runners, everywhere::ItsRoom},
};
use std::{
    fs,
    net::{Ipv4Addr, TcpListener},
    sync::Arc,
};

struct Serves(u16);

impl Keeper for Serves {
    fn branch(&self, room: ThreadId) -> Option<String> {
        Owner.branch(room)
    }

    fn model_key(&self, room: ThreadId, profile: ProfileId) -> Reply<'_, String> {
        Owner.model_key(room, profile)
    }

    fn refused(&self, _: ThreadId, _: Refused) {}

    fn pushed(&self, _: ThreadId) {}
}

impl Landlord for Serves {
    fn lodger(&self, thread: ThreadId) -> Result<Lodger, String> {
        let port = Some(self.0);
        Ok(Lodger {
            port,
            ..Owner.lodger(thread)?
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn its_dev_server_answers_outside_only_while_it_runs() {
    if !may_make_one().await {
        return;
    }
    let folder = meh_testing::Folder::new();
    let port = {
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        free.local_addr().unwrap().port()
    };
    let thread = ThreadId::made_at(1);
    let room = Room::of(&folder.join("rooms"), thread);
    room.make().unwrap();
    let work = folder.join("work");
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("hello"), "from inside").unwrap();
    let grounds = Grounds {
        landlord: Arc::new(Serves(port)),
        ..grounds(Home(folder.join("meh")), Internet::nowhere())
    };
    let lodging = Lodging {
        room,
        store: folder.join("store"),
        repository: "acme/api".to_owned(),
    };
    let its = Arc::new(InRoom::new(
        Arc::new(grounds),
        thread,
        lodging,
        work.clone(),
    ));
    assert_eq!(its.leads_in(), None, "nobody runs there yet");
    let runners = runners(&its);
    let spec = StartScript {
        thread,
        kind: ScriptKind::Setup,
        script: "exec python3 -m http.server --bind 127.0.0.1 \"$PORT\"".to_owned(),
        folder: work,
        port: Some(port),
        path: None,
        limit_ms: 60_000,
    };
    let script = runners.runtime().start_script(spec.clone()).await.unwrap();
    let asks = async || {
        let http = meh_link::tls::internet().no_proxy().build().unwrap();
        let its = http.get(format!("http://localhost:{port}/hello"));
        its.send().await.ok()?.text().await.ok()
    };
    let said = meh_testing::until(asks, Option::is_some).await;
    assert_eq!(said.as_deref(), Some("from inside"));
    assert!(its.leads_in().is_some());
    {
        let _busy = does_nothing(&runners).await;
        assert_eq!(its.serves(port), Ok(true));
    }

    runners.runtime().stop_server(thread, port).await.unwrap();
    {
        let _busy = does_nothing(&runners).await;
        assert_eq!(its.serves(port), Ok(false), "its runner can't say so");
    }
    assert_eq!(asks().await, None);
    drop(script);

    let _again = runners.runtime().start_script(spec).await.unwrap();
    meh_testing::until(asks, Option::is_some).await;
    runners.shutdown_all().await;
    let serves = async || its.serves(port).unwrap();
    meh_testing::until(serves, |serves| !serves).await;
}

#[cfg(target_os = "macos")]
async fn does_nothing(_: &Arc<Runners>) {}

#[cfg(target_os = "linux")]
struct DoesNothing(rustix::process::Pid);

#[cfg(target_os = "linux")]
impl Drop for DoesNothing {
    fn drop(&mut self) {
        let _ = rustix::process::kill_process(self.0, rustix::process::Signal::CONT);
    }
}

#[cfg(target_os = "linux")]
async fn does_nothing(runners: &Arc<Runners>) -> DoesNothing {
    use rustix::process::{Pid, Signal, kill_process};
    let runner = runners.runtime().runners()[0];
    let pid = Pid::from_raw(runner.cast_signed()).unwrap();
    let busy = DoesNothing(pid);
    kill_process(pid, Signal::STOP).unwrap();
    let state = async || {
        let its = fs::read_to_string(format!("/proc/{runner}/stat")).unwrap();
        its.rsplit_once(") ").unwrap().1.starts_with('T')
    };
    meh_testing::until(state, |is_stopped| *is_stopped).await;
    busy
}
