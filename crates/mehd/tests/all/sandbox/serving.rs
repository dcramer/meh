use super::{Owner, grounds, may_make_one, runners};
use meh_link::sites::Sites;
use meh_proto::id::ProfileId;
use meh_proto::id::ThreadId;
use mehd::{
    adapter::Reply,
    habitat::Lodging,
    habitat::sandbox::{
        Grounds, InRoom, Landlord, answers,
        door::{Keeper, Lodger, Refused},
        room::Room,
    },
    home::Home,
    internet::Internet,
    runner::{ScriptKind, StartScript, everywhere::ItsRoom},
};
use std::{
    fs,
    net::{Ipv4Addr, TcpListener},
    sync::Arc,
};

struct Serves(u16);

impl Keeper for Serves {
    fn sites(&self) -> Sites {
        Owner.sites()
    }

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
#[ignore = "needs a system that may make a sandbox"]
async fn its_dev_server_answers_outside_only_while_it_runs() {
    may_make_one().await;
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
    let script = runners.runtime().start_script(spec).await.unwrap();
    let asks = async || {
        let http = meh_link::tls::internet().no_proxy().build().unwrap();
        let its = http.get(format!("http://localhost:{port}/hello"));
        its.send().await.ok()?.text().await.ok()
    };
    let said = meh_testing::until(asks, Option::is_some).await;
    assert_eq!(said.as_deref(), Some("from inside"));
    assert!(its.leads_in().is_some());
    assert!(
        meh_telemetry::blocking(move || answers(port))
            .await
            .unwrap()
    );

    drop(script);
    runners.shutdown_all().await;
    assert!(
        !meh_telemetry::blocking(move || answers(port))
            .await
            .unwrap()
    );
}
