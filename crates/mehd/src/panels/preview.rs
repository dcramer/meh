use super::{Context, Panel, show};
use crate::adapter::Reply;
use meh_daemon_common::formatting::error_string;
use meh_link::{
    api::{Fetch, Fetched},
    pairing::Bytes,
    rpc::RpcError,
};
use meh_proto::{
    content::Block,
    event::EventKind,
    ui::{Shown, Tab, View},
};
use serde_json::Value;
use std::{sync::OnceLock, time::Duration};

pub struct Preview;

impl Panel for Preview {
    fn id(&self) -> &'static str {
        "preview"
    }

    fn name(&self) -> &'static str {
        "Dev server"
    }

    fn icon(&self) -> &'static str {
        "globe"
    }

    fn tab(&self, context: &Context<'_>, tab: Tab) -> Option<Tab> {
        let port = context
            .local_device
            .worker()
            .local(context.thread)
            .ok()?
            .port?;
        let runtime = context.local_device.runtime();
        runtime.preview_host(context.thread)?;
        runtime
            .probe_local_port(context.thread, port)
            .ok()?
            .then(|| Tab {
                url: Some(format!("http://localhost:{port}/")),
                ..tab
            })
    }

    fn act<'a>(&'a self, context: Context<'a>, action: Value) -> Reply<'a, Shown, RpcError> {
        Box::pin(async move {
            let worker = context.local_device.worker();
            if action["do"] == "stop" {
                stop(&context).await?;
            }
            let mut url = None;
            let mut after = 0;
            loop {
                let page = worker
                    .after(context.thread, after, 500)
                    .map_err(error_string)?;
                let Some(last) = page.last() else { break };
                after = last.seq;
                for event in page {
                    if let EventKind::Shown { content, by, .. } = event.kind
                        && by == "preview"
                        && let Some(Block::ResourceLink { uri, .. }) = content.into_iter().next()
                    {
                        url = Some(uri);
                    }
                }
            }
            if url.is_none()
                && let Some(port) = worker.local(context.thread).map_err(error_string)?.port
                && context
                    .local_device
                    .runtime()
                    .preview_host(context.thread)
                    .is_some()
                && serves(&context, port).await?
            {
                url = Some(format!("http://localhost:{port}/"));
            }
            Ok(show(View::Page { url }))
        })
    }
}

async fn serves(context: &Context<'_>, port: u16) -> Result<bool, String> {
    let (runtime, thread) = (context.local_device.runtime_arc(), context.thread);
    let looks = meh_telemetry::blocking(move || runtime.probe_local_port(thread, port));
    looks.await.map_err(error_string)?
}

async fn stop(context: &Context<'_>) -> Result<(), RpcError> {
    let local = context
        .local_device
        .worker()
        .local(context.thread)
        .map_err(error_string)?;
    let Some(port) = local.port else {
        return Ok(());
    };
    let runtime = context.local_device.runtime();
    runtime.stop_server(context.thread, port).await?;
    if serves(context, port).await? {
        return Err(format!("something still answers on port {port}").into());
    }
    Ok(())
}

const HOP: [&str; 8] = [
    "connection",
    "content-length",
    "host",
    "keep-alive",
    "proxy-authorization",
    "te",
    "transfer-encoding",
    "upgrade",
];
const LARGEST: usize = 32 * 1024 * 1024;
const POLICY: &str = "content-security-policy";
const ONLY_LEADS_OUT: &str = "default-src 'self' meh-preview: https: wss: data: blob: \
     'unsafe-inline' 'unsafe-eval'; form-action 'self' meh-preview: https:";

pub fn only_leading_out(mut fetched: Fetched) -> Fetched {
    let is_policy = |(name, _): &mut (String, String)| name.eq_ignore_ascii_case(POLICY);
    let its_own = fetched.headers.extract_if(.., is_policy);
    let its_own = its_own.map(|(_, policy)| policy);
    let all: Vec<_> = its_own.chain([ONLY_LEADS_OUT.to_owned()]).collect();
    fetched.headers.push((POLICY.to_owned(), all.join(", ")));
    fetched
}

pub fn nothing_listens(port: u16) -> String {
    format!("nothing is listening on port {port}")
}

pub async fn fetch(host: &str, fetch: Fetch) -> Result<Fetched, String> {
    static HTTP: OnceLock<reqwest::Client> = OnceLock::new();
    let http = HTTP.get_or_init(|| {
        meh_link::tls::internet()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(60))
            .build()
            .expect("these settings are valid")
    });
    let method: reqwest::Method = fetch.method.parse().map_err(error_string)?;
    let path = fetch.path.trim_start_matches('/');
    let mut request = http.request(method, format!("http://{host}:{}/{path}", fetch.port));
    for (name, value) in &fetch.headers {
        if !HOP.contains(&name.to_ascii_lowercase().as_str()) {
            request = request.header(name, value);
        }
    }
    let mut response = request.body(fetch.body.0).send().await.map_err(|error| {
        if error.is_connect() {
            nothing_listens(fetch.port)
        } else {
            error_string(error)
        }
    })?;
    let header = |(name, value): (&reqwest::header::HeaderName, &reqwest::header::HeaderValue)| {
        let kept = !HOP.contains(&name.as_str());
        kept.then(|| Some((name.to_string(), value.to_str().ok()?.to_owned())))?
    };
    let headers = response.headers().iter().filter_map(header).collect();
    let status = response.status().as_u16();
    let mut body = vec![];
    while let Some(chunk) = response.chunk().await.map_err(error_string)? {
        body.extend_from_slice(&chunk);
        if body.len() > LARGEST {
            return Err("that's too big to preview".to_owned());
        }
    }
    Ok(Fetched {
        status,
        headers,
        body: Bytes(body),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn a_sandboxes_page_reaches_nothing_nearby_and_keeps_its_own_policy() {
        let said = |headers: &[(&str, &str)]| {
            let headers = headers
                .iter()
                .map(|(name, its)| ((*name).into(), (*its).into()));
            let fetched = only_leading_out(Fetched {
                status: 200,
                headers: headers.collect(),
                body: Bytes(vec![]),
            });
            fetched.headers
        };
        let policy = |its: &str| (POLICY.to_owned(), its.to_owned());
        assert_eq!(said(&[]), [policy(ONLY_LEADS_OUT)]);
        let html = ("content-type", "text/html");
        let its_own = said(&[("Content-Security-Policy", "img-src 'none'"), html]);
        let both = policy(&format!("img-src 'none', {ONLY_LEADS_OUT}"));
        assert_eq!(its_own, [(html.0.to_owned(), html.1.to_owned()), both]);
        let mut sources = ONLY_LEADS_OUT.split([' ', ';']);
        assert!(sources.all(|its| !["http:", "ws:", "*"].contains(&its)));
    }

    #[tokio::test]
    async fn fetches_from_this_computer_only() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![0; 4096];
            let n = socket.read(&mut request).await.unwrap();
            let reply = "HTTP/1.1 404 Not Found\r\nX-Mine: yes\r\nContent-Length: 2\r\n\r\nno";
            socket.write_all(reply.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&request[..n]).into_owned()
        });
        let headers = vec![
            ("accept".into(), "text/html".into()),
            ("Host".into(), "evil".into()),
        ];
        let path = "@example.com/a?b=1".to_owned();
        let request = Fetch {
            port,
            method: "GET".into(),
            path,
            headers,
            body: Bytes(vec![]),
        };
        let fetched = fetch("localhost", request).await.unwrap();
        assert_eq!(
            (fetched.status, fetched.body.0.as_slice()),
            (404, &b"no"[..])
        );
        assert!(fetched.headers.contains(&("x-mine".into(), "yes".into())));
        let heard = server.await.unwrap();
        assert!(heard.starts_with("GET /@example.com/a?b=1 "), "{heard}");
        assert!(
            heard.contains(&format!("host: localhost:{port}")),
            "{heard}"
        );
    }
}
