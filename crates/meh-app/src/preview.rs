//! A page from the thread's dev server, brought through the gateway, so nothing on that
//! computer has to be reachable from here (GW4). Other addresses open as they are.

use crate::{
    look::look,
    page::origin,
    shell::Shell,
    ui::{self, Weight},
    web::Web,
};
use gpui_kit::{
    component::input::{Input, InputEvent, InputState},
    *,
};
use meh_client::link::Link;
use meh_link::{api::Fetch, pairing::Bytes};
use meh_proto::id::ThreadId;
use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, Mutex},
};
use wry::{RequestAsyncResponder, WebViewBuilder, http::Response};

const SCHEME: &str = "meh-preview";

/// Which thread's computer to ask. Behind a lock because the web view's own threads
/// read it.
type Source = Arc<Mutex<Option<(Link, ThreadId)>>>;

pub struct Preview {
    web: Rc<Web>,
    source: Source,
    pub bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    field: Entity<InputState>,
    /// As you'd write it: "http://localhost:5173/".
    url: Option<String>,
}

impl Preview {
    pub fn new(window: &mut Window, cx: &mut Context<Shell>) -> anyhow::Result<Self> {
        let source = Source::default();
        let builder = WebViewBuilder::new()
            .with_incognito(true)
            .with_background_color((0xff, 0xff, 0xff, 0xff))
            .with_devtools(true)
            .with_asynchronous_custom_protocol(SCHEME.into(), serve(source.clone()))
            // Pages can only go where a browser could: never to the conversation's own
            // schemes, or to files.
            .with_navigation_handler(|url| is_page(&url))
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_url("about:blank");
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Open a URL"));
        cx.subscribe_in(&field, window, |shell, field, event, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. })
                && let Some(preview) = &mut shell.side.preview
            {
                let typed = field.read(cx).value().to_string();
                preview.go(&typed);
                cx.notify();
            }
        })
        .detach();
        Ok(Self {
            web: Web::new(window, builder)?,
            source,
            bounds: Rc::default(),
            field,
            url: None,
        })
    }

    pub fn web(&self) -> &Rc<Web> {
        &self.web
    }

    pub fn show(
        &mut self,
        link: &Link,
        thread: ThreadId,
        url: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        let was = self
            .source
            .lock()
            .ok()
            .and_then(|mut source| source.replace((link.clone(), thread)));
        let moved = was.is_none_or(|(_, was)| was != thread);
        if moved {
            self.url = None;
            self.web.go("about:blank");
        }
        if let Some(url) = url
            && self.url.is_none()
        {
            self.go(url);
        }
        let text = self.url.clone().unwrap_or_default();
        if !self.field.focus_handle(cx).is_focused(window) {
            self.field
                .update(cx, |field, cx| field.set_value(text, window, cx));
        }
    }

    fn go(&mut self, typed: &str) {
        let Some(url) = read_url(typed) else { return };
        self.web.go(&inside(&url));
        self.url = Some(url);
    }

    pub fn render(&self, holes: &ui::Holes, cx: &mut Context<Shell>) -> AnyElement {
        let look = look(cx);
        self.bounds.set(None);
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .px(px(10.))
            .py(px(6.))
            .child(
                ui::icon_button("reload", "rotate-cw", "Reload", holes, cx).on_click(cx.listener(
                    |shell, _, _, _| {
                        if let Some(preview) = &shell.side.preview {
                            preview.web.reload();
                        }
                    },
                )),
            )
            .child(
                div()
                    .flex_1()
                    .rounded(px(6.))
                    .bg(look.raise)
                    .px(px(8.))
                    .child(
                        Input::new(&self.field)
                            .appearance(false)
                            .aria_label("Address"),
                    )
                    .children(crate::names::spot("Address")),
            );
        let body = if self.url.is_some() {
            let bounds = self.bounds.clone();
            canvas(move |at, _, _| bounds.set(Some(at)), |_, (), _, _| {})
                .flex_1()
                .w_full()
                .into_any_element()
        } else {
            let field = self.field.clone();
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .px(px(28.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Nothing to preview yet"))
                .child(
                    ui::quiet("When the agent or you start a dev server, it shows up here. You can also open a URL.", cx)
                        .text_center(),
                )
                .child(ui::button("open-url", "Open a URL", Weight::Plain, cx).on_click(cx.listener(
                    move |_, _, window, cx| field.update(cx, |field, cx| field.focus(window, cx)),
                )))
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(bar)
            .child(body)
            .into_any_element()
    }
}

/// What people type: "5173", "localhost:5173/a", "example.com".
fn read_url(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    if typed.parse::<u16>().is_ok() {
        return Some(format!("http://localhost:{typed}/"));
    }
    if typed.starts_with("http://") || typed.starts_with("https://") {
        return Some(typed.to_owned());
    }
    if typed.contains("://") || typed.starts_with("javascript:") || typed.starts_with("data:") {
        return None;
    }
    let local = ["localhost", "127.0.0.1", "[::1]"]
        .iter()
        .any(|host| typed.starts_with(host));
    Some(format!(
        "{}://{typed}",
        if local { "http" } else { "https" }
    ))
}

/// A page on that computer becomes one of ours. The port is the host, so its own links,
/// such as `/style.css`, come back here too.
fn inside(url: &str) -> String {
    let local = [
        "http://localhost",
        "http://127.0.0.1",
        "http://[::1]",
        "http://0.0.0.0",
    ]
    .iter()
    .find_map(|host| url.strip_prefix(host))
    .filter(|rest| rest.is_empty() || rest.starts_with([':', '/', '?']));
    let Some(rest) = local else {
        return url.to_owned();
    };
    let (port, path) = match rest.strip_prefix(':') {
        Some(rest) => rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len())),
        None => ("80", rest),
    };
    let slash = if path.starts_with('/') { "" } else { "/" };
    if cfg!(any(windows, target_os = "android")) {
        format!("{}/{port}{slash}{path}", origin(SCHEME, ""))
    } else {
        format!("{SCHEME}://{port}{slash}{path}")
    }
}

fn is_page(url: &str) -> bool {
    url == "about:blank"
        || url.starts_with(&format!("{SCHEME}:"))
        || ((url.starts_with("http://") || url.starts_with("https://"))
            && !["meh.localhost", "meh-app.localhost"]
                .iter()
                .any(|own| url.contains(&format!("//{own}"))))
}

fn serve(
    source: Source,
) -> impl Fn(&str, wry::http::Request<Vec<u8>>, RequestAsyncResponder) + Send + Sync {
    move |_, request, responder| {
        let say = |status: u16, text: String| {
            let page = format!(
                "<!doctype html><meta charset=utf-8><body style=\"font:15px/1.6 system-ui;padding:32px;color:#5e5c57\">{}",
                text.replace('&', "&amp;").replace('<', "&lt;")
            );
            Response::builder()
                .status(status)
                .header("Content-Type", "text/html")
                .body(page.into_bytes())
                .unwrap_or_default()
        };
        let uri = request.uri().clone();
        let whole = uri.path_and_query().map_or("/", |path| path.as_str());
        let host_is_port = uri.host().and_then(|host| host.parse::<u16>().ok());
        let (port, path) = match host_is_port {
            Some(port) => (Some(port), whole.to_owned()),
            // Windows: the port is the first part of the path.
            None => {
                let (port, rest) = whole
                    .trim_start_matches('/')
                    .split_once('/')
                    .unwrap_or_default();
                (port.parse().ok(), format!("/{rest}"))
            }
        };
        let from = source.lock().ok().and_then(|source| source.clone());
        let (Some(port), Some((link, thread))) = (port, from) else {
            return responder.respond(say(404, "Nothing to show here.".into()));
        };
        let headers = request
            .headers()
            .iter()
            .filter(|(name, _)| !["origin", "referer"].contains(&name.as_str()))
            .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_owned())))
            .collect();
        let method = request.method().to_string();
        let asked = link.fetch(
            thread,
            Fetch {
                port,
                method,
                path,
                headers,
                body: Bytes(request.into_body()),
            },
        );
        link.spawn(async move {
            responder.respond(match asked.await {
                Ok(fetched) => {
                    let mut response = Response::builder().status(fetched.status);
                    for (name, value) in &fetched.headers {
                        let value = if name.eq_ignore_ascii_case("location") {
                            inside(value)
                        } else {
                            value.clone()
                        };
                        response = response.header(name, value);
                    }
                    response.body(fetched.body.0).unwrap_or_default()
                }
                Err(error) => say(502, format!("Couldn't load this page: {error}.")),
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // GPUI has one of its own.
    use std::prelude::v1::test;

    #[test]
    fn local_pages_come_through_the_gateway_and_others_do_not() {
        assert_eq!(read_url("5173").as_deref(), Some("http://localhost:5173/"));
        assert_eq!(
            read_url("localhost:5173/a").as_deref(),
            Some("http://localhost:5173/a")
        );
        assert_eq!(
            read_url("example.com").as_deref(),
            Some("https://example.com")
        );
        for bad in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "meh://page/",
        ] {
            assert_eq!(read_url(bad), None, "{bad}");
        }
        if !cfg!(windows) {
            assert_eq!(
                inside("http://localhost:5173/a?b"),
                "meh-preview://5173/a?b"
            );
            assert_eq!(inside("http://localhost:5173"), "meh-preview://5173/");
            assert_eq!(inside("http://localhost/"), "meh-preview://80/");
        }
        assert_eq!(inside("https://example.com/"), "https://example.com/");
        assert_eq!(
            inside("http://localhost.evil.dev/"),
            "http://localhost.evil.dev/"
        );
    }

    #[test]
    fn a_page_cannot_open_mehs_own() {
        assert!(is_page("https://example.com/") && is_page("meh-preview://5173/"));
        for url in [
            "meh://page/",
            "meh-app://frame/x",
            "file:///etc/passwd",
            "http://meh.localhost/",
        ] {
            assert!(!is_page(url), "{url}");
        }
    }
}
