use meh_client::link::Link;
use meh_desktop::{
    carried::Carried,
    giving::{self, Give},
};
use meh_link::{
    api::{ErrorCode, Order, Report, What, WorkerCommand, WorkerInfo, for_worker::TakePart, order},
    build::{Build, PART, Running, sum_of, unpack},
    client::{self, ClientError},
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
};
use meh_proto::id::DeviceId;
use mehd::gateway::{Gateway, http};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{runtime::Handle, sync::mpsc::UnboundedReceiver, time::timeout};

const KIND: &str = "mehd-linux-x64";
const SIZE: usize = 2 * PART + 7;

struct Place(PathBuf);

impl Place {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("meh-giving-{}", DeviceId::made_at(1)));
        std::fs::create_dir_all(folder.join("gateway")).unwrap();
        Self(folder)
    }

    fn carries(&self, kind: &str, version: &str) -> Carried {
        let path = self.0.join(kind);
        let bytes: Vec<u8> = (0..SIZE).map(|at| (at % 251) as u8).collect();
        std::fs::write(&path, bytes).unwrap();
        let build = Build {
            file: kind.into(),
            version: version.into(),
            sum: sum_of(&path).unwrap(),
            size: SIZE as u64,
            proof: None,
        };
        Carried { path, build }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn takes_one(gateway: Gateway, link: u64, mut orders: UnboundedReceiver<Order>) -> Vec<u8> {
    let mut all = vec![];
    while let Some(asked) = orders.recv().await {
        let What::Worker(order::Worker { command }) = asked.what else {
            continue;
        };
        let answer = match command {
            WorkerCommand::TakeBuild(_) => serde_json::Value::Null,
            WorkerCommand::TakePart(TakePart { at, bytes, packed }) => {
                assert!(packed);
                assert_eq!(at, all.len() as u64);
                all.extend(unpack(&bytes.0).unwrap());
                (all.len() == SIZE).into()
            }
            _ => continue,
        };
        let answer = Report::Answer {
            order: asked.id,
            result: Ok(answer),
        };
        gateway.report(gateway.id(), link, vec![answer]).unwrap();
        if all.len() == SIZE {
            break;
        }
    }
    all
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_gives_what_the_gateway_wants_and_can_go() {
    let place = Place::new();
    let (own, own_key) = (DeviceId::made_at(1), DeviceKey::generate());
    let gateway = Gateway::open(&place.0.join("gateway"), own, own_key, "atlas");
    let gateway = gateway.unwrap();
    let addresses = ["127.0.0.1:0".parse().unwrap()];
    let listening = http::serve(gateway.clone(), &addresses).await.unwrap();
    let running = Running {
        file: KIND.into(),
        sum: "0".repeat(64),
        takes_any: true,
        unpacks: true,
    };
    let hello = Report::Hello {
        info: WorkerInfo {
            release: "1.0.0".into(),
            build: Some(running),
            ..WorkerInfo::default()
        },
        threads: BTreeMap::new(),
        projects: BTreeMap::new(),
        profiles: BTreeMap::new(),
    };
    let (its_link, orders) = gateway.link(own);
    assert!(gateway.report(own, its_link, vec![hello]).unwrap());

    let code = gateway.new_code().code.parse().unwrap();
    let key = DeviceKey::generate();
    let introduction = Introduction {
        id: DeviceId::made_at(2),
        key: key.public(),
        name: "laptop".into(),
        kind: DeviceKind::App,
    };
    let address = listening[0].to_string();
    let paired = client::pair(&address, &code, false, introduction).await;
    let link = Link::new(paired.unwrap().0, key, Handle::current()).unwrap();

    let old = Give::Offer(vec![place.carries(KIND, "0.9.0")]);
    let refused = giving::give(&link, old, Some(own), |_| {})
        .await
        .unwrap_err();
    let is_no = matches!(
        refused,
        ClientError::Refused {
            code: ErrorCode::Refused,
            ..
        }
    );
    assert!(is_no, "{refused}");

    let carried = [KIND, "mehd-darwin-x64"].map(|kind| place.carries(kind, "1.1.0"));
    let percents = Arc::new(Mutex::new(vec![]));
    let heard = percents.clone();
    let give = Give::Offer(carried.to_vec());
    let given = giving::give(&link, give.clone(), None, move |percent| {
        heard.lock().unwrap().push(percent);
    });
    given.await.unwrap();
    assert_eq!(*percents.lock().unwrap(), [0, 49, 99, 100], "only its own");
    giving::give(&link, give, None, |_| panic!("it has that one"))
        .await
        .unwrap();
    drop(link);

    gateway.is_proven();
    let handing = tokio::spawn(gateway.clone().hand_out());
    let took = timeout(
        Duration::from_secs(10),
        takes_one(gateway, its_link, orders),
    );
    let took = took.await.unwrap();
    assert_eq!(took, std::fs::read(&carried[0].path).unwrap());
    handing.abort();
}
