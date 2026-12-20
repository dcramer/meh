use super::*;
use meh_link::{
    api::{members::GetLog, proof_of_key},
    keys::Purpose,
    pairing::Code,
};
use tokio::sync::watch;

fn introduces(key: &DeviceKey) -> Introduction {
    Introduction {
        id: DeviceId::made_at(1),
        key: key.public(),
        name: "desktop".into(),
        kind: DeviceKind::App,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_pairs_and_signs_in() {
    let net = Net::new().await;
    let (key, code) = (DeviceKey::generate(), net.gateway.new_code());
    let code = code.code.0.parse().unwrap();
    let (paired, _) = client::pair(&net.address, &code, false, introduces(&key))
        .await
        .unwrap();
    assert_eq!(paired.addresses, std::slice::from_ref(&net.address));
    let app = Client::new(paired, key).unwrap();
    let index = app.ask(GetIndex {}).await.unwrap();
    assert!(index.state.devices.contains_key(&app.paired().device));
}

#[tokio::test(flavor = "multi_thread")]
async fn who_made_a_code_and_who_used_it_is_in_the_log() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let kind = Some(DeviceKind::Phone);
    let made = app.ask(MakeCode { kind }).await.unwrap();
    net.join_with(made, "phone", DeviceKind::Phone).await;
    let code = Hidden("K7Q4M2".into());
    app.ask(TypeCode { code, device: None }).await.unwrap();
    let limit = Some(2);
    let log = app.ask(GetLog { limit, after: None }).await.unwrap();
    let did: Vec<_> = log.items.iter().map(|it| it.what.as_str()).collect();
    assert_eq!(did, ["asked to add a device", did[1]]);
    assert!(did[1].starts_with("paired the phone phone"), "{did:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_app_finds_the_gateway_and_an_app_lets_it_in_with_its_code() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let seen = client::see_gateway(&net.address).await.unwrap();
    assert_eq!(seen.gateway, net.gateway.id());
    assert_eq!(
        seen.name,
        net.gateway.index().state.devices[&seen.gateway].name
    );

    let (key, code) = (DeviceKey::generate(), Code::generate());
    let new = introduces(&key);
    let device = new.id;
    let (heard, mut is_heard) = watch::channel(None);
    let (address, its_code) = (net.address.clone(), code.clone());
    let joins = tokio::spawn(async move {
        client::pair_once_let_in(&address, &its_code, new, None, heard).await
    });
    is_heard
        .wait_for(|heard| *heard == Some(true))
        .await
        .unwrap();
    let waiting = app.ask(GetIndex {}).await.unwrap().waiting;
    let waiting: Vec<_> = waiting.iter().map(|it| (it.device, &it.name[..])).collect();
    assert_eq!(waiting, [(device, "desktop")]);

    let code = Hidden(code.reveal().to_owned());
    let device = Some(device);
    app.ask(TypeCode { code, device }).await.unwrap();
    let (paired, _) = joins.await.unwrap().unwrap();
    assert_eq!(paired.gateway, seen.gateway);
    let index = app.ask(GetIndex {}).await.unwrap();
    assert_eq!(index.waiting, []);
    assert!(index.state.devices.contains_key(&paired.device));
}

async fn posts(address: &str, path: &str, body: Value) -> Value {
    let http = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .build()
        .unwrap();
    let url = format!("https://{address}{path}");
    let answer = http.post(url).json(&body).send().await.unwrap();
    answer.json().await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_from_before_v2_signs_in_for_its_update_and_nothing_else() {
    let net = Net::new().await;
    let key = DeviceKey::generate();
    let device = Introduction {
        kind: DeviceKind::Computer,
        ..introduces(&key)
    };
    let code = net.gateway.new_code().code.0.parse().unwrap();
    client::pair(&net.address, &code, false, device.clone())
        .await
        .unwrap();
    let mut receipt = json!("");
    for _ in 0..3 {
        let made = posts(&net.address, "/v1/challenge", Value::Null).await;
        let challenge: Bytes = serde_json::from_value(made["challenge"].clone()).unwrap();
        let proof = proof_of_key(net.gateway.id(), &challenge);
        let signature = Bytes(key.sign(Purpose::SignIn, &proof));
        let says = json!({
            "device": device.id,
            "challenge": challenge,
            "signature": signature,
            "receipt": receipt,
        });
        let token = posts(&net.address, "/v1/token", says).await;
        assert!(token["token"].is_string() && token["expires_in_ms"].is_u64());
        receipt = token["receipt"].clone();
        assert_eq!(net.gateway.odd_sign_ins(device.id), 0);
    }
    for path in ["/v1/pair/start", "/v1/index", "/v1/changes", "/v1/updates"] {
        let refused = posts(&net.address, path, json!({})).await;
        assert_eq!(refused["code"], "too_old", "{path}");
        assert!(refused["error"].is_string(), "{path}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_can_only_ask_whats_for_strangers() {
    let net = Net::new().await;
    let made = posts(&net.address, "/v2/challenges", json!({})).await;
    assert!(made["challenge"].is_string());
    for path in ["/v2/codes", "/v2/codes/typed", "/v2/leave"] {
        let refused = posts(&net.address, path, json!({"code": "K7Q4M2"})).await;
        assert_eq!(refused["code"], "signed_out", "{path}");
    }
    let too_much = json!({"message": "A".repeat(64 * 1024)});
    let refused = posts(&net.address, "/v2/pairings", too_much).await;
    assert_eq!(refused["code"], "too_large");
}
