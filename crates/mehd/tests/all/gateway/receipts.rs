use super::*;
use meh_link::client::Paired;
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
    }
}
