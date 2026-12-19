use super::*;
use meh_link::{
    client::Paired,
    concern::{Concern, Suspended},
};
use std::path::Path;
use tokio::task::JoinSet;

async fn signs_in(paired: &Paired, folder: &Path) {
    let key = DeviceKey::load_or_create(&folder.join("device.key")).unwrap();
    let client = Client::new(paired.clone(), key).unwrap();
    client.get::<Index>("/v1/index").await.unwrap();
}

async fn joined(net: &Net, folder: &Path) -> Paired {
    std::fs::create_dir_all(folder).unwrap();
    let app = net.join("laptop", DeviceKind::App).await;
    let _kept = app.key().replace(&folder.join("device.key")).unwrap();
    app.paired().clone()
}

impl Net {
    fn is_asked_about(&self, paired: &Paired) -> bool {
        let devices = self.gateway.index().state.devices;
        let concerns = &devices[&paired.device].concerns;
        concerns.contains_key(&Concern::CopiedKey)
    }
}

fn copied(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for name in ["device.key", "device.receipt"] {
        std::fs::copy(from.join(name), to.join(name)).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn whatever_shares_a_key_file_is_one_device() {
    let net = Net::new().await;
    let folder = net.dir.join("laptop");
    let paired = joined(&net, &folder).await;
    let mut all = JoinSet::new();
    for _ in 0..8 {
        let (paired, folder, gateway) = (paired.clone(), folder.clone(), net.gateway.clone());
        all.spawn(async move {
            for _ in 0..10 {
                signs_in(&paired, &folder).await;
                assert_eq!(gateway.odd_sign_ins(paired.device), 0);
            }
        });
    }
    while let Some(done) = all.join_next().await {
        done.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_showed_a_receipt_always_has_to() {
    let net = Net::new().await;
    let folder = net.dir.join("laptop");
    let app = net.join("laptop", DeviceKind::App).await;
    let paired = app.paired().clone();
    let without = || async {
        let client = Client::new(paired.clone(), app.key().clone()).unwrap();
        client.get::<Index>("/v1/index").await
    };
    assert!(app.key().file().is_none());
    for _ in 0..3 {
        without().await.expect("it hasn't updated yet");
    }

    std::fs::create_dir_all(&folder).unwrap();
    let _kept = app.key().replace(&folder.join("device.key")).unwrap();
    signs_in(&paired, &folder).await;
    signs_in(&paired, &folder).await;
    let refused = without().await;
    assert!(matches!(refused, Err(ClientError::TooOld)), "{refused:?}");
    signs_in(&paired, &folder).await;
    assert_eq!(net.gateway.odd_sign_ins(paired.device), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copied_key_is_noticed_and_still_let_in() {
    let net = Net::new().await;
    let (own, copy) = (net.dir.join("laptop"), net.dir.join("copy"));
    let paired = joined(&net, &own).await;
    signs_in(&paired, &own).await;
    signs_in(&paired, &own).await;
    copied(&own, &copy);
    signs_in(&paired, &copy).await;
    assert_eq!(
        net.gateway.odd_sign_ins(paired.device),
        0,
        "nobody could tell"
    );
    for (who, odd) in [(&own, 0), (&copy, 1), (&own, 2), (&copy, 3)] {
        signs_in(&paired, who).await;
        assert_eq!(net.gateway.odd_sign_ins(paired.device), odd);
        assert_eq!(net.is_asked_about(&paired), odd >= 2);
    }

    let id = paired.device;
    let why = Some(Concern::CopiedKey);
    let suspended = Some(Suspended { since_ms: 1, why });
    net.gateway
        .set(Op::DeviceSuspended { id, suspended })
        .unwrap();
    assert!(!net.is_asked_about(&paired), "that was the answer");
    let device = net.gateway.index().state.devices[&id].clone();
    let its = device.suspended.unwrap();
    assert_eq!(its.why, why, "it still says why");
    let suspended = None;
    net.gateway
        .set(Op::DeviceSuspended { id, suspended })
        .unwrap();
    for (who, odd) in [(&copy, 0), (&own, 1), (&copy, 2)] {
        signs_in(&paired, who).await;
        assert_eq!(net.gateway.odd_sign_ins(id), odd, "it's watched afresh");
        assert_eq!(net.is_asked_about(&paired), odd >= 2);
    }
}
