use crate::{
    fence,
    look::look,
    opening::{Opening, Screen},
    page::origin,
    panel::Region,
    shell::Shell,
    ui,
    web::Web,
};
use gpui_kit::{
    component::input::{Input, InputEvent, InputState},
    *,
};
use meh_client::{
    link::Link,
    tabs::{Key, address},
};
use meh_link::{api::Fetch, pairing::Bytes};
use meh_proto::id::ThreadId;
use std::{
    rc::Rc,
    sync::{Arc, Mutex},
};
use wry::{PageLoadEvent, RequestAsyncResponder, http::Response};

const SCHEME: &str = "meh-preview";

type Loading = Arc<Mutex<Option<Opening>>>;

pub struct Preview {
    web: Rc<Web>,
    pub bounds: Region,
    pub field: Entity<InputState>,
}

impl Preview {
    pub fn new(
        link: Link,
        thread: ThreadId,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let web = Rc::<Web>::default();
        let (making, first) = (Rc::downgrade(&web), inside(url));
        let loading: Loading = Arc::new(Mutex::new(Some(Opening::of(Screen::Page))));
        cx.spawn_in(window, async move |shell, cx| {
            let mut context = None;
            let builder = fence::outside(&mut context)
                .with_incognito(true)
                .with_background_color((0xff, 0xff, 0xff, 0xff))
                .with_devtools(true)
                .with_asynchronous_custom_protocol(
                    SCHEME.into(),
                    serve(link, thread, loading.clone()),
                )
                .with_on_page_load_handler(move |event, _| {
                    if matches!(event, PageLoadEvent::Finished)
                        && let Some(opening) = loading.lock().ok().and_then(|mut it| it.take())
                    {
                        opening.shown();
                    }
                })
                .with_navigation_handler(|url| is_page(&url))
                .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
                .with_url(first);
            let made = Web::make(&making, cx, builder);
            let _ = shell.update(cx, |shell, cx| match made {
                Ok(()) => cx.notify(),
                Err(error) => shell.web_failed(&making, &error.to_string(), cx),
            });
        })
        .detach();
        let text = address(url).to_owned();
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("A port or a URL")
                .default_value(text)
        });
        cx.subscribe_in(&field, window, |shell, field, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                let typed = field.read(cx).value().to_string();
                shell.go_to_page(&typed, window, cx);
            }
        })
        .detach();
        Self {
            web,
            bounds: Rc::default(),
            field,
        }
    }

    pub fn web(&self) -> &Rc<Web> {
        &self.web
    }

    pub fn go(&self, url: &str, window: &mut Window, cx: &mut Context<Shell>) {
        self.web.go(&inside(url));
        let text = address(url).to_owned();
        self.field
            .update(cx, |field, cx| field.set_value(text, window, cx));
    }

    pub fn render(
        &self,
        url: &str,
        opens_elsewhere: bool,
        holes: &ui::Holes,
        cx: &mut Context<Shell>,
    ) -> AnyElement {
        let look = look(cx);
        let at = Key::Page(url.to_owned());
        let does = |id, icon, name, act: fn(&Self)| {
            let at = at.clone();
            ui::icon_button(id, icon, name, holes, cx).on_click(cx.listener(
                move |shell, _, _, _| {
                    if let Some(page) = shell.side.pages.get(&at) {
                        act(page);
                    }
                },
            ))
        };
        let back = does("page-back", "arrow-left", "Back", |page| {
            page.web.run("history.back()");
        });
        let reload = does("reload", "rotate-cw", "Reload", |page| page.web.reload());
        let out = opens_elsewhere.then(|| {
            let url = url.to_owned();
            let name = "Open in your browser";
            ui::icon_button("page-out", "external-link", name, holes, cx)
                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
        });
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .px(px(10.))
            .pb(px(8.))
            .child(back)
            .child(reload)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .rounded(px(6.))
                    .bg(look.raise)
                    .px(px(8.))
                    .child(
                        Input::new(&self.field)
                            .appearance(false)
                            .aria_label("Address"),
                    )
                    .children(crate::names::spot("Address")),
            )
            .children(out);
        let bounds = self.bounds.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(bar)
            .child(
                canvas(move |at, _, _| bounds.set(Some(at)), |_, (), _, _| {})
                    .flex_1()
                    .mx(px(8.))
                    .mb(px(8.)),
            )
            .into_any_element()
    }
}

pub fn read_url(typed: &str) -> Option<String> {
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
    link: Link,
    thread: ThreadId,
    loading: Loading,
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
            None => {
                let (port, rest) = whole
                    .trim_start_matches('/')
                    .split_once('/')
                    .unwrap_or_default();
                (port.parse().ok(), format!("/{rest}"))
            }
        };
        let Some(port) = port else {
            return responder.respond(say(404, "Nothing to show here.".into()));
        };
        let headers = request
            .headers()
            .iter()
            .filter(|(name, _)| !["origin", "referer"].contains(&name.as_str()))
            .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_owned())))
            .collect();
        let method = request.method().to_string();
        let fetch = Fetch {
            port,
            method,
            path,
            headers,
            body: Bytes(request.into_body()),
        };
        let asked = match loading.lock().ok().as_deref() {
            Some(Some(opening)) => opening.within(|| link.fetch(thread, fetch)),
            _ => link.fetch(thread, fetch),
        };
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
