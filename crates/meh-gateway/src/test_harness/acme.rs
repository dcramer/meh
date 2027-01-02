use super::{Bench, Laptop, on_the_internet};
use crate::{
    Gateway,
    shared::{access::Caller, sign_ins},
};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::Request,
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
};
use meh_link::{
    api::{
        Hidden, Scope,
        connectors::{FinishSignIn, SignOut, StartSignIn},
        settings::Change,
    },
    shared::ToolOwner,
};
use meh_proto::extension::{ExtensionId, Package};
use meh_testing::WebhookRelay;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tokio::sync::Semaphore;
use tower_service::Service as _;

const ID: &str = "own:acme";
pub const SERVER: &str = "https://acme.dev/mcp";
const REDIRECT: &str = "http://127.0.0.1:9/auth/callback";

#[derive(Clone, Debug)]
pub struct Says {
    status: StatusCode,
    header: Option<(&'static str, String)>,
    body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub url: String,
    pub authorization: Option<String>,
    pub sentry: Option<String>,
    pub idempotency_key: Option<String>,
}

struct Known {
    says: BTreeMap<String, Says>,
    asked: Vec<Asked>,
    wrote: Vec<(String, Value)>,
    granted: usize,
    exchanges: Vec<String>,
    who: Option<&'static str>,
    user_id: Option<&'static str>,
    user_name: Option<String>,
    lasts_s: u64,
    renews: bool,
    board: Value,
}

#[derive(Clone)]
struct Service {
    known: Arc<Mutex<Known>>,
    lets: Arc<Semaphore>,
    relay: WebhookRelay,
    tickets: Arc<Mutex<Option<Router>>>,
}

fn sent(headers: &HeaderMap, name: &str) -> Option<String> {
    let its = headers.get(name)?;
    Some(its.to_str().unwrap().to_owned())
}

impl Service {
    async fn answers(self, to: String, request: Request) -> Response {
        if to.starts_with("hooks.acme.dev/") {
            return self.relay.answers(request).await;
        }
        if to.starts_with("tickets.acme.dev/") {
            let router = self.tickets.lock().unwrap().clone();
            let answered = router.unwrap().call(request).await;
            return answered.unwrap_or_else(|never| match never {});
        }
        let query = request.uri().query().map(|its| format!("?{its}"));
        let url = format!("https://{to}{}", query.unwrap_or_default());
        if to == "acme.dev/token" || to == "sentry.io/oauth/token/" {
            let form = to_bytes(request.into_body(), usize::MAX).await.unwrap();
            let form = String::from_utf8_lossy(&form).into_owned();
            let mut known = self.known.lock().unwrap();
            known.exchanges.push(form);
            known.granted += 1;
            let token = format!("access-{}", known.granted);
            let refresh = known.renews.then(|| format!("refresh-{}", known.granted));
            let granted = json!({"access_token": token, "expires_in": known.lasts_s,
                "refresh_token": refresh, "user": {"id": known.user_id, "email": known.who, "name": known.user_name}});
            return Json(granted).into_response();
        }
        let sent_by = sent(request.headers(), "authorization");
        let asked = Asked {
            url: url.clone(),
            authorization: sent_by.clone(),
            sentry: sent(request.headers(), "x-sentry-auth"),
            idempotency_key: sent(request.headers(), "idempotency-key"),
        };
        self.known.lock().unwrap().asked.push(asked);
        let is_a_post = request.method() == Method::POST;
        let body = to_bytes(request.into_body(), usize::MAX).await;
        let body = body.ok().filter(|_| is_a_post);
        let wrote: Option<Value> = body.and_then(|body| serde_json::from_slice(&body).ok());
        if let Some(body) = wrote.clone() {
            self.known.lock().unwrap().wrote.push((url.clone(), body));
        }
        drop(self.lets.acquire().await.unwrap());
        if url == SERVER {
            return self.answers_as_mcp(sent_by, wrote);
        }
        let says = self.known.lock().unwrap().says.get(&url).cloned();
        let Some(Says {
            status,
            header,
            body,
        }) = says
        else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let mut answer = (status, body).into_response();
        if let Some((name, value)) = header {
            answer.headers_mut().insert(name, value.parse().unwrap());
        }
        answer
    }

    fn answers_as_mcp(&self, sent_by: Option<String>, asked: Option<Value>) -> Response {
        let asked = asked.unwrap_or_default();
        let result = match asked["method"].as_str().unwrap_or_default() {
            "initialize" => json!({"protocolVersion": "2025-06-18",
                "capabilities": {"tools": {}, "resources": {}},
                "serverInfo": {"name": "acme", "version": "1"}}),
            "tools/list" => json!({"tools": []}),
            "resources/read" => {
                let uri = &asked["params"]["uri"];
                let board = &self.known.lock().unwrap().board;
                let read = json!({"uri": uri, "sent_by": sent_by, "board": board});
                json!({"contents": [{"uri": uri, "mimeType": "application/json",
                    "text": read.to_string()}]})
            }
            _ => return StatusCode::ACCEPTED.into_response(),
        };
        Json(json!({"jsonrpc": "2.0", "id": asked["id"], "result": result})).into_response()
    }
}

pub struct Acme {
    pub gateway: Gateway,
    pub laptop: Laptop,
    pub id: ExtensionId,
    service: Service,
}

pub fn package(change: impl FnOnce(&mut Value)) -> Package {
    let mut ours = json!({
        "api": 11, "name": "Acme", "settings": {"exports": "sentry"},
        "account": {
            "authorize": "https://acme.dev/authorize",
            "token": "https://acme.dev/token",
            "client": "c1",
            "hosts": {"acme.dev": "Bearer", "eu.acme.dev": "Acme-Bearer"},
        },
    });
    change(&mut ours);
    let all = json!({"name": "acme", "extensions": {"tools.meh": ours}});
    Package::new(all.to_string(), "export default {};")
}

pub fn webhook_relay() -> Package {
    package(|its| {
        its["api"] = json!(23);
        its["hosts"] = json!(["hooks.acme.dev"]);
        its["webhook_relay"] = json!(true);
        its["account"]["resource"] = json!("https://hooks.acme.dev");
        its["account"]["hosts"] = json!({"hooks.acme.dev": "Bearer"});
    })
}

impl Acme {
    pub async fn opens() -> (Self, Bench) {
        let known = Known {
            says: BTreeMap::new(),
            asked: vec![],
            wrote: vec![],
            granted: 0,
            exchanges: vec![],
            who: None,
            user_id: None,
            user_name: None,
            lasts_s: 9999,
            renews: false,
            board: Value::Null,
        };
        let service = Service {
            known: Arc::new(Mutex::new(known)),
            lets: Arc::new(Semaphore::new(1)),
            relay: WebhookRelay::at("https://hooks.acme.dev"),
            tickets: Arc::default(),
        };
        let answers = service.clone();
        let internet = on_the_internet(move |to, request| answers.clone().answers(to, request));
        let bench = Bench::on(internet.await);
        let laptop = Laptop::joins(&bench.gateway);
        let its = Self {
            gateway: bench.gateway.clone(),
            laptop,
            id: ID.parse().unwrap(),
            service,
        };
        its.keeps(package(|_| ()));
        (its, bench)
    }

    pub fn relay(&self) -> WebhookRelay {
        self.service.relay.clone()
    }

    pub fn serves_tickets(&self, router: Router) {
        *self.service.tickets.lock().unwrap() = Some(router);
    }

    pub fn caller(&self) -> Caller {
        self.gateway
            .lets_in(self.laptop.id, &[Scope::Admin])
            .unwrap()
    }

    pub fn keeps(&self, package: Package) {
        self.gateway.keeps(ID, package);
    }

    pub fn turned(&self, on: bool) {
        let extension = ID.to_owned();
        let turned = Change::TurnExtension { extension, on };
        self.gateway.set(turned).unwrap();
    }

    pub fn removes(&self) {
        let extension = ID.to_owned();
        let removed = Change::RemoveExtension { extension };
        self.gateway.set(removed).unwrap();
    }

    pub fn drawn_for(&self) -> String {
        let state = self.gateway.index().state;
        state.drawn_for(self.id).unwrap_or_default()
    }

    pub async fn signs_in_as(&self, who: Option<&'static str>) {
        self.service.known.lock().unwrap().who = who;
        self.signs_in().await;
    }

    pub async fn signs_in_for(&self, seconds: u64) {
        self.grants_for(seconds);
        self.signs_in().await;
    }

    pub fn has_user_id(&self, id: Option<&'static str>) {
        self.service.known.lock().unwrap().user_id = id;
    }

    pub fn has_user_name(&self, name: Option<&str>) {
        self.service.known.lock().unwrap().user_name = name.map(str::to_owned);
    }

    pub fn renews(&self) {
        self.service.known.lock().unwrap().renews = true;
    }

    pub fn grants_for(&self, seconds: u64) {
        self.service.known.lock().unwrap().lasts_s = seconds;
    }

    pub async fn signs_in(&self) {
        self.signs_in_to(self.id).await;
    }

    pub async fn opens_the_sign_in_of(&self, extension: ExtensionId) -> url::Url {
        let asked = StartSignIn {
            connector: extension.into(),
            redirect: REDIRECT.into(),
        };
        let started = sign_ins::start(self.gateway.clone(), self.caller(), asked).await;
        started.unwrap().url.parse().unwrap()
    }

    pub async fn signs_in_to(&self, extension: ExtensionId) {
        let url = self.opens_the_sign_in_of(extension).await;
        self.finishes_that_of(extension, &url).await.unwrap();
    }

    pub async fn finishes(&self, url: &url::Url) -> crate::Result<()> {
        self.finishes_that_of(self.id, url).await
    }

    async fn finishes_that_of(&self, extension: ExtensionId, url: &url::Url) -> crate::Result<()> {
        let connector = ToolOwner::from(extension);
        let state = url.query_pairs().find(|(name, _)| name == "state");
        let back = Hidden(format!("{REDIRECT}?code=c&state={}", state.unwrap().1));
        let asked = FinishSignIn { connector, back };
        let finishes = sign_ins::finish(self.gateway.clone(), self.caller(), asked, |_, _, _| ());
        self.while_it_works(finishes).await
    }

    pub async fn signs_out(&self) {
        let connector = ToolOwner::from(self.id);
        let out = sign_ins::sign_out(
            self.gateway.clone(),
            self.caller(),
            SignOut { connector },
            |_, _| (),
        );
        self.while_it_works(out).await.unwrap();
    }

    pub async fn while_it_works<T>(&self, what: impl Future<Output = T>) -> T {
        let works = tokio::spawn(self.gateway.clone().works());
        let ended = meh_testing::soon(what).await;
        works.abort();
        let _ = works.await;
        ended
    }

    pub fn says(&self, url: &str, status: u16, link: Option<&str>, body: impl ToString) {
        let link = link.map(|link| ("link", link));
        self.says_with(url, status, link, body);
    }

    pub fn says_with(
        &self,
        url: &str,
        status: u16,
        header: Option<(&'static str, &str)>,
        body: impl ToString,
    ) {
        let says = Says {
            status: StatusCode::from_u16(status).unwrap(),
            header: header.map(|(name, value)| (name, value.to_owned())),
            body: body.to_string(),
        };
        let mut known = self.service.known.lock().unwrap();
        known.says.insert(url.to_owned(), says);
    }

    pub fn has_board(&self, board: Value) {
        self.service.known.lock().unwrap().board = board;
    }

    pub fn resources_read(&self) -> usize {
        let known = self.service.known.lock().unwrap();
        let reads = known.wrote.iter();
        reads
            .filter(|(_, body)| body["method"] == "resources/read")
            .count()
    }

    pub fn asked(&self) -> Vec<Asked> {
        std::mem::take(&mut self.service.known.lock().unwrap().asked)
    }

    pub fn exchanges(&self) -> Vec<String> {
        std::mem::take(&mut self.service.known.lock().unwrap().exchanges)
    }

    pub fn wrote(&self) -> Vec<(String, Value)> {
        std::mem::take(&mut self.service.known.lock().unwrap().wrote)
    }

    pub fn holds_its_answers(&self) {
        self.service.lets.forget_permits(1);
    }

    pub fn answers_again(&self) {
        self.service.lets.add_permits(1);
    }

    pub async fn is_asked(&self) {
        self.is_asked_for("").await;
    }

    pub async fn is_asked_for(&self, start: &str) {
        let is_asked = async || {
            let known = self.service.known.lock().unwrap();
            known.asked.iter().any(|it| it.url.starts_with(start))
        };
        meh_testing::until(is_asked, |is_it| *is_it).await;
    }
}
