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

const IS_THERE_WITHIN: Duration = Duration::from_secs(30);

pub struct Outside {
    leads: Matcher,
    http: reqwest::Client,
}

fn innermost(error: &dyn Error) -> String {
    let mut its = error;
    while let Some(source) = its.source() {
        its = source;
    }
    its.to_string()
}

impl Outside {
    pub fn new(around: &Around) -> Result<Self, String> {
        let text = |value: &Option<String>| value.clone().unwrap_or_default();
        let leads = Matcher::builder()
            .http(text(&around.http))
            .https(text(&around.https))
            .no(text(&around.no));
        let mut http = meh_link::tls::internet()
            .redirect(Policy::none())
            .no_proxy()
            .connect_timeout(IS_THERE_WITHIN);
        let no = around.no.as_deref().and_then(NoProxy::from_string);
        let its = [
            around.http.as_ref().map(Proxy::http),
            around.https.as_ref().map(Proxy::https),
        ];
        for proxy in its.into_iter().flatten() {
            let proxy = proxy.map_err(|why| innermost(&why))?;
            http = http.proxy(proxy.no_proxy(no.clone()));
        }
        Ok(Self {
            leads: leads.build(),
            http: http.build().map_err(|why| innermost(&why))?,
        })
    }

    pub async fn asks(&self, request: reqwest::Request) -> Result<reqwest::Response, String> {
        let answer = self.http.execute(request).await;
        answer.map_err(|why| innermost(&why.without_url()))
    }

    pub async fn reaches(&self, host: &str, port: u16) -> Result<TcpStream, String> {
        let within = timeout(IS_THERE_WITHIN, self.goes_to(host, port)).await;
        within.map_err(|_| "it took too long".to_owned())?
    }

    async fn goes_to(&self, host: &str, port: u16) -> Result<TcpStream, String> {
        let to: Uri = format!("https://{host}:{port}")
            .parse()
            .map_err(|_| "that isn't an address".to_owned())?;
        let Some(proxy) = self.leads.intercept(&to) else {
            let to = (host.trim_matches(['[', ']']), port);
            return TcpStream::connect(to).await.map_err(|why| why.to_string());
        };
        let its = proxy.uri().clone();
        let stream = match its.scheme_str() {
            Some("http") => {
                let mut tunnel = Tunnel::new(its, HttpConnector::new());
                if let Some(auth) = proxy.basic_auth() {
                    tunnel = tunnel.with_auth(auth.clone());
                }
                tunnel.call(to).await.map_err(|why| innermost(&why))
            }
            Some(scheme @ ("socks5" | "socks5h")) => {
                let mut socks = SocksV5::new(its.clone(), HttpConnector::new());
                socks = socks.local_dns(scheme == "socks5");
                if let Some((user, password)) = proxy.raw_auth() {
                    socks = socks.with_auth(user.to_owned(), password.to_owned());
                }
                socks.call(to).await.map_err(|why| innermost(&why))
            }
            scheme => {
                let scheme = scheme.unwrap_or("that");
                return Err(format!("meh can't go through a proxy with {scheme}"));
            }
        };
        stream.map(TokioIo::into_inner)
    }
}
