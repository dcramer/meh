use crate::{
    gateway_client::GatewayClient,
    log_error,
    repository::{Remote, Toward, on_github},
};
use axum::{
    Router,
    extract::{Request, State},
    http::{
        HeaderValue, StatusCode,
        header::{AUTHORIZATION, WWW_AUTHENTICATE},
    },
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use meh_daemon_common::{
    git_request::{GitRequest, NOT_ALLOWED},
    http_response::text_response,
    random_token::random_token,
};
use std::{io, path::Path, process::Command};
use tokio::{net::TcpListener, task::AbortHandle};

const PASSWORD_ENV: &str = "MEH_PASSAGE_KEY";
const USER: &str = "meh";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProxyUse {
    IfTheComputersGitCant,
    Always,
}

impl ProxyUse {
    pub fn to_read(for_a_sandbox: bool) -> Self {
        match for_a_sandbox {
            true => Self::Always,
            false => Self::IfTheComputersGitCant,
        }
    }
}

pub struct GitProxy {
    pub used: ProxyUse,
    address: String,
    password: String,
    remote_url: String,
    repository: String,
    server: AbortHandle,
}

impl Drop for GitProxy {
    fn drop(&mut self) {
        self.server.abort();
    }
}

#[derive(Clone)]
struct ProxyState {
    gateway_client: GatewayClient,
    repository: String,
    authorization: HeaderValue,
}

impl GitProxy {
    pub async fn start(
        gateway_client: GatewayClient,
        folder: &Path,
        toward: Toward,
        used: ProxyUse,
    ) -> Option<Self> {
        let folder = folder.to_owned();
        let find = move || on_github(&folder, &toward);
        let remote = meh_telemetry::blocking(find).await.ok().flatten()?;
        if !gateway_client.can_proxy(&remote.repository).await {
            return None;
        }
        let proxy = Self::serve(gateway_client, remote, used).await;
        log_error("couldn't open a way to GitHub", proxy)
    }

    async fn serve(
        gateway_client: GatewayClient,
        remote: Remote,
        used: ProxyUse,
    ) -> io::Result<Self> {
        let Remote {
            written,
            repository,
        } = remote;
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let (address, password) = (format!("http://{}", listener.local_addr()?), random_token());
        let authorization = format!("Basic {}", STANDARD.encode(format!("{USER}:{password}")));
        let state = ProxyState {
            gateway_client,
            repository: repository.clone(),
            authorization: authorization.try_into().map_err(io::Error::other)?,
        };
        let router = Router::new().fallback(handle).with_state(state);
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok(Self {
            used,
            address,
            password,
            remote_url: written,
            repository,
            server: server.abort_handle(),
        })
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn repository(&self) -> &str {
        &self.repository
    }

    fn git_config(&self) -> Vec<String> {
        let (address, remote, repository) = (&self.address, &self.remote_url, &self.repository);
        let proxy_url = format!("url.{address}/{repository}.git");
        let helper = format!("credential.{address}.helper");
        let settings = [
            format!("{proxy_url}.insteadOf={remote}"),
            format!("{proxy_url}.pushInsteadOf={remote}"),
            format!("http.{address}/.proxy="),
            format!("{helper}="),
            format!(
                "{helper}=!f() {{ test \"$1\" = get && printf 'username={USER}\\npassword=%s\\n' \"${PASSWORD_ENV}\"; }}; f"
            ),
        ];
        let settings = settings.into_iter();
        settings.flat_map(|it| ["-c".to_owned(), it]).collect()
    }

    pub fn leads(&self, mut git: Command) -> Command {
        git.args(self.git_config())
            .env(PASSWORD_ENV, &self.password);
        git
    }

    #[cfg(test)]
    pub fn pretend(address: &str, password: &str, remote_url: &str, repository: &str) -> Self {
        Self {
            used: ProxyUse::IfTheComputersGitCant,
            address: address.to_owned(),
            password: password.to_owned(),
            remote_url: remote_url.to_owned(),
            repository: repository.to_owned(),
            server: tokio::spawn(async {}).abort_handle(),
        }
    }
}

async fn handle(State(state): State<ProxyState>, received: Request) -> Response {
    let (parts, body) = received.into_parts();
    if parts.headers.get(AUTHORIZATION) != Some(&state.authorization) {
        let ask = [(WWW_AUTHENTICATE, "Basic realm=\"meh\"")];
        return (StatusCode::UNAUTHORIZED, ask).into_response();
    }
    let prefix = format!("/{}.git/", state.repository);
    let path = parts.uri.path().to_owned();
    let Some(rest) = path.strip_prefix(&prefix) else {
        return text_response(StatusCode::NOT_FOUND, "this is for another repository");
    };
    let request = GitRequest::new(state.repository, rest, parts, body);
    if !request.is_allowed() {
        return text_response(StatusCode::FORBIDDEN, NOT_ALLOWED);
    }
    state.gateway_client.proxy_git(request).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway_server;
    use meh_gateway::Gateway;
    use meh_link::{
        client::{Client, pair},
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
    };
    use meh_proto::id::DeviceId;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
    };

    #[tokio::test(flavor = "multi_thread")]
    async fn a_hook_gets_to_its_repository_and_nothing_else_of_the_gateway() {
        let folder = meh_testing::TestDir::new();
        let (own, key) = (DeviceId::made_at(1), DeviceKey::generate());
        let gateway = Gateway::open(&folder, own, key, "atlas").unwrap();
        let here = ["127.0.0.1:0".parse().unwrap()];
        let listening = gateway_server::serve(gateway.clone(), None, &here)
            .await
            .unwrap();
        let address = listening[0].to_string();
        let code = gateway.new_code().code.0.parse().unwrap();
        let key = DeviceKey::generate();
        let introduction = Introduction {
            id: DeviceId::made_at(2),
            key: key.public(),
            name: "gpu-01".into(),
            kind: DeviceKind::Computer,
        };
        let paired = pair(&address, &code, introduction).await.unwrap().0;
        let gateway_client = GatewayClient::Remote(Client::new(paired, key).unwrap());
        let remote = Remote {
            written: "https://github.com/acme/api.git".into(),
            repository: "acme/api".into(),
        };
        let proxy = GitProxy::serve(gateway_client, remote, ProxyUse::Always)
            .await
            .unwrap();
        let at = proxy.address.strip_prefix("http://").unwrap();
        let key = STANDARD.encode(format!("{USER}:{}", proxy.password));
        for up in ["..", "%2e%2e", ".%2E"] {
            let path = format!("/acme/api.git/{up}/{up}/{up}/{up}/v1/index");
            let ask = format!(
                "GET {path} HTTP/1.1\r\nhost: meh\r\nauthorization: Basic {key}\r\nconnection: close\r\n\r\n"
            );
            let mut hook = TcpStream::connect(at).await.unwrap();
            hook.write_all(ask.as_bytes()).await.unwrap();
            let mut said = String::new();
            hook.read_to_string(&mut said).await.unwrap();
            assert!(said.starts_with("HTTP/1.1 403"), "{path}: {said}");
            assert!(said.contains("only passes on what git asks"), "{said}");
        }
    }
}
