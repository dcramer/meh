use super::mind::{Does, Mind};
use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::{
        HeaderMap, StatusCode, Uri,
        header::{AUTHORIZATION, CONTENT_TYPE},
    },
    response::{IntoResponse, Response},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_testing::{Requirement, require};
use serde_json::{Value, json};
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream},
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        ServerConfig,
        crypto::aws_lc_rs,
        pki_types::{CertificateDer, PrivatePkcs8KeyDer},
    },
};

const ANTHROPIC: &str = "api.anthropic.com";
pub const SLOWLY: &str = "Take your time";
const THINKS_FOR: Duration = Duration::from_secs(3);

pub struct Asked {
    pub path: String,
    pub paid_with: String,
    pub team: Option<String>,
    pub request: Value,
}

type Heard = Arc<Mutex<Vec<Asked>>>;

pub struct Certificate {
    pub pem: String,
    tls: TlsAcceptor,
}

impl Certificate {
    pub fn for_anthropic() -> Self {
        let own = rcgen::generate_simple_self_signed([ANTHROPIC.to_owned()]).unwrap();
        let certificate: CertificateDer<'static> = own.cert.der().clone();
        let text = STANDARD.encode(&certificate);
        let lines: Vec<_> = text
            .as_bytes()
            .chunks(64)
            .map(String::from_utf8_lossy)
            .collect();
        let lines = lines.join("\n");
        let key = PrivatePkcs8KeyDer::from(own.signing_key.serialize_der());
        let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate], key.into())
            .unwrap();
        Self {
            pem: format!("-----BEGIN CERTIFICATE-----\n{lines}\n-----END CERTIFICATE-----\n"),
            tls: TlsAcceptor::from(Arc::new(config)),
        }
    }
}

pub struct PretendAnthropic {
    pub url: String,
    pub mind: Mind,
    heard: Heard,
}

impl PretendAnthropic {
    pub async fn as_an_address_and_a_proxy(certificate: &Certificate) -> Self {
        let (heard, mind) = (Heard::default(), Mind::default());
        let state = (heard.clone(), mind.clone());
        let app = Router::new().fallback(respond).with_state(state);
        let (server, api) = listen().await;
        tokio::spawn(async move { axum::serve(server, app).await });
        let (listener, address) = listen().await;
        let tls = certificate.tls.clone();
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                tokio::spawn(pass_on(client, tls.clone(), api));
            }
        });
        Self {
            url: format!("http://{address}"),
            mind,
            heard,
        }
    }

    pub fn conversations(&self) -> Vec<String> {
        let heard = self.heard.lock().unwrap();
        let work = heard
            .iter()
            .filter(|asked| asked.path == "/v1/messages" && !is_for_a_name(&asked.request));
        work.map(|asked| asked.request["messages"].to_string())
            .collect()
    }

    pub fn heard(&self) -> Vec<Asked> {
        std::mem::take(&mut *self.heard.lock().unwrap())
    }
}

pub fn without_the_internet(test: impl Future<Output = ()>) {
    require(Requirement::LimitsOnPorts);
    #[cfg(target_os = "linux")]
    allow_only_ports_from(1024);
    tokio::runtime::Runtime::new().unwrap().block_on(test);
}

#[cfg(target_os = "linux")]
fn allow_only_ports_from(first: u16) {
    use landlock::{
        AccessNet, CompatLevel, Compatible, NetPort, Ruleset, RulesetAttr, RulesetCreatedAttr,
        RulesetError,
    };
    let allowed = (first..=u16::MAX)
        .map(|port| Ok::<_, RulesetError>(NetPort::new(port, AccessNet::ConnectTcp)));
    Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessNet::ConnectTcp)
        .and_then(Ruleset::create)
        .and_then(|rules| rules.add_rules(allowed))
        .and_then(|rules| rules.restrict_self())
        .unwrap();
}

pub async fn listen() -> (TcpListener, SocketAddr) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    (listener, address)
}

async fn pass_on(mut client: TcpStream, tls: TlsAcceptor, api: SocketAddr) -> std::io::Result<()> {
    let mut start = [0; 8];
    loop {
        match client.peek(&mut start).await? {
            0 => return Ok(()),
            8 => break,
            _ => meh_testing::pretend_it_takes(Duration::from_millis(1)).await,
        }
    }
    let mut api = TcpStream::connect(api).await?;
    if &start != b"CONNECT " {
        copy_bidirectional(&mut client, &mut api).await?;
        return Ok(());
    }
    let mut asked = vec![];
    while !asked.ends_with(b"\r\n\r\n") {
        asked.push(client.read_u8().await?);
    }
    if !asked.starts_with(format!("CONNECT {ANTHROPIC}:443 ").as_bytes()) {
        return client.write_all(b"HTTP/1.1 403 Forbidden\r\n\r\n").await;
    }
    client.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await?;
    let mut client = tls.accept(client).await?;
    copy_bidirectional(&mut client, &mut api).await?;
    Ok(())
}

pub async fn thinks_if_told_to(conversation: &Value) {
    let last = conversation.as_array().and_then(|messages| messages.last());
    if last.is_some_and(|last| last.to_string().contains(SLOWLY)) {
        meh_testing::pretend_it_takes(THINKS_FOR).await;
    }
}

pub fn is_for_a_name(request: &Value) -> bool {
    request["output_config"]["format"]["type"] == "json_schema"
}

async fn respond(
    State((heard, mind)): State<(Heard, Mind)>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let with = ["x-api-key", AUTHORIZATION.as_str()].map(header);
    let with: Vec<_> = with.into_iter().flatten().collect();
    let is_work = uri.path() == "/v1/messages";
    let request = serde_json::from_slice(&body).unwrap_or_default();
    let does = if is_for_a_name(&request) {
        Does::Says(r#"{"title":"Token refresh race"}"#.to_owned())
    } else {
        mind.does(&request)
    };
    let number = rand::random::<u32>();
    let conversation = request["messages"].clone();
    heard.lock().unwrap().push(Asked {
        path: uri.path().to_owned(),
        paid_with: with.join(" and "),
        team: header("x-team").map(str::to_owned),
        request,
    });
    if !is_work {
        return StatusCode::NOT_FOUND.into_response();
    }
    thinks_if_told_to(&conversation).await;
    let usage = json!({"input_tokens": 3, "output_tokens": 1});
    let (block, delta, stops) = match does {
        Does::Uses(name, input) => (
            json!({"type": "tool_use", "id": format!("toolu_{number}"), "name": name, "input": {}}),
            json!({"type": "input_json_delta", "partial_json": input.to_string()}),
            "tool_use",
        ),
        Does::Says(said) => (
            json!({"type": "text", "text": ""}),
            json!({"type": "text_delta", "text": said}),
            "end_turn",
        ),
    };
    let events = [
        json!({"type": "message_start", "message": {"id": format!("msg_{number}"), "type": "message", "role": "assistant",
            "model": "claude-sonnet-5-5", "content": [], "stop_reason": null, "usage": usage}}),
        json!({"type": "content_block_start", "index": 0, "content_block": block}),
        json!({"type": "content_block_delta", "index": 0, "delta": delta}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": stops}, "usage": {"output_tokens": 2}}),
        json!({"type": "message_stop"}),
    ];
    let line = |event: &Value| {
        let kind = event["type"].as_str().unwrap();
        format!("event: {kind}\ndata: {event}\n\n")
    };
    let body: String = events.iter().map(line).collect();
    ([(CONTENT_TYPE, "text/event-stream")], body).into_response()
}
