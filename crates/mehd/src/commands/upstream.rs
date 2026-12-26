use super::Around;
use hyper::Uri;
use hyper_util::{
    client::{
        legacy::connect::{
            HttpConnector,
            proxy::{SocksV5, Tunnel},
        },
        proxy::matcher::Matcher,
    },
    rt::TokioIo,
};
use reqwest::{NoProxy, Proxy, redirect::Policy};
use std::{error::Error, time::Duration};
use tokio::{net::TcpStream, time::timeout};
use tower_service::Service;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

pub struct Upstream {
    proxy_matcher: Matcher,
    http: reqwest::Client,
}

fn root_cause_message(error: &dyn Error) -> String {
    let mut current = error;
    while let Some(source) = current.source() {
        current = source;
    }
    current.to_string()
}

impl Upstream {
    pub fn new(around: &Around) -> Result<Self, String> {
        let text = |value: &Option<String>| value.clone().unwrap_or_default();
        let proxy_matcher = Matcher::builder()
            .http(text(&around.http))
            .https(text(&around.https))
            .no(text(&around.no));
        let mut http = meh_link::tls::internet()
            .redirect(Policy::none())
            .no_proxy()
            .connect_timeout(CONNECT_TIMEOUT);
        let no_proxy = around.no.as_deref().and_then(NoProxy::from_string);
        let proxies = [
            around.http.as_ref().map(Proxy::http),
            around.https.as_ref().map(Proxy::https),
        ];
        for proxy in proxies.into_iter().flatten() {
            let proxy = proxy.map_err(|why| root_cause_message(&why))?;
            http = http.proxy(proxy.no_proxy(no_proxy.clone()));
        }
        Ok(Self {
            proxy_matcher: proxy_matcher.build(),
            http: http.build().map_err(|why| root_cause_message(&why))?,
        })
    }

    pub async fn send_http(&self, request: reqwest::Request) -> Result<reqwest::Response, String> {
        let response = self.http.execute(request).await;
        response.map_err(|why| root_cause_message(&why.without_url()))
    }

    pub async fn connect_tcp(&self, host: &str, port: u16) -> Result<TcpStream, String> {
        let result = timeout(CONNECT_TIMEOUT, self.open_tcp_stream(host, port)).await;
        result.map_err(|_| "it took too long".to_owned())?
    }

    async fn open_tcp_stream(&self, host: &str, port: u16) -> Result<TcpStream, String> {
        let uri: Uri = format!("https://{host}:{port}")
            .parse()
            .map_err(|_| "that isn't an address".to_owned())?;
        let Some(proxy) = self.proxy_matcher.intercept(&uri) else {
            let target = (host.trim_matches(['[', ']']), port);
            return TcpStream::connect(target)
                .await
                .map_err(|why| why.to_string());
        };
        let proxy_uri = proxy.uri().clone();
        let stream = match proxy_uri.scheme_str() {
            Some("http") => {
                let mut tunnel = Tunnel::new(proxy_uri, HttpConnector::new());
                if let Some(auth) = proxy.basic_auth() {
                    tunnel = tunnel.with_auth(auth.clone());
                }
                tunnel
                    .call(uri)
                    .await
                    .map_err(|why| root_cause_message(&why))
            }
            Some(scheme @ ("socks5" | "socks5h")) => {
                let mut socks = SocksV5::new(proxy_uri.clone(), HttpConnector::new());
                socks = socks.local_dns(scheme == "socks5");
                if let Some((user, password)) = proxy.raw_auth() {
                    socks = socks.with_auth(user.to_owned(), password.to_owned());
                }
                socks
                    .call(uri)
                    .await
                    .map_err(|why| root_cause_message(&why))
            }
            scheme => {
                let scheme = scheme.unwrap_or("that");
                return Err(format!("meh can't go through a proxy with {scheme}"));
            }
        };
        stream.map(TokioIo::into_inner)
    }
}
