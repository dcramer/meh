use crate::{fence, panel::Region, shell::Shell, ui, web::Web};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_client::{
    live::Live,
    opening::{Opening, Screen},
    tabs::{Key, address, local_port},
};
use meh_link::{
    api::{Fetch, threads::FetchFromPort},
    listen::leads_near,
    pairing::Bytes,
};
use meh_proto::id::ThreadId;
use std::{
    rc::Rc,
    sync::{Arc, Mutex},
};
use wry::{
    PageLoadEvent, RequestAsyncResponder,
    http::{HeaderMap, Response, Uri},
};

const SCHEME: &str = "meh-preview";
const BY_HTTP: bool = cfg!(windows);

type Loading = Arc<Mutex<Option<Opening>>>;

pub struct Preview {
    web: Rc<Web>,
    pub bounds: Region,
    pub field: Entity<InputState>,
}

#[cfg(target_os = "linux")]
fn take_shortcut(pressed: &Keystroke, shell: &WeakEntity<Shell>, cx: &AsyncWindowContext) -> bool {
    let Some(action) = crate::keys::pressed_outside(pressed) else {
        return false;
    };
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        let _ = shell.update_in(cx, |shell, window, cx| {
            shell.let_go_of_page(cx);
            window.dispatch_action(action, cx);
        });
    })
    .detach();
    true
}

impl Preview {
    pub fn new(
        live: Live,
        thread: ThreadId,
        url: &str,
        only_leads_out: bool,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let web = Rc::<Web>::default();
        let (making, first) = (Rc::downgrade(&web), inside(url));
        let port = local_port(url);
        let loading: Loading = Arc::new(Mutex::new(Some(Opening::of(Screen::Page))));
        let serves = loading.clone();
        cx.spawn_in(window, async move |shell, cx| {
            let mut context = None;
            let builder = fence::outside(&mut context)
                .with_incognito(true)
                .with_background_color((0xff, 0xff, 0xff, 0xff))
                .with_devtools(true)
                .with_on_page_load_handler(move |event, _| {
                    if matches!(event, PageLoadEvent::Finished)
                        && let Some(opening) = loading.lock().ok().and_then(|mut it| it.take())
                    {
                        opening.shown();
                    }
                })
                .with_navigation_handler(move |url| is_page(&url, port, only_leads_out))
                .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
                .with_url(first);
            let builder = match port {
                Some(port) => builder.with_asynchronous_custom_protocol(
                    SCHEME.into(),
                    serve(live, thread, port, serves),
                ),
                None => builder,
            };
            let made = Web::make(&making, cx, builder, || {});
            #[cfg(target_os = "linux")]
            if let Some(web) = making.upgrade() {
                let (shell, cx) = (shell.clone(), cx.clone());
                web.on_unused_key(move |pressed| take_shortcut(pressed, &shell, &cx));
            }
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
                crate::names::field("Address", ui::input(&self.field).aria_label("Address"))
                    .flex_1()
                    .min_w_0(),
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

fn inside(url: &str) -> String {
    let Some(port) = local_port(url) else {
        return url.to_owned();
    };
    let rest = url.trim_start_matches("http://");
    let path = &rest[rest.find(['/', '?', '#']).unwrap_or(rest.len())..];
    let slash = if path.starts_with('/') { "" } else { "/" };
    format!("{}{slash}{path}", page_origin(port, BY_HTTP))
}

fn page_origin(port: u16, by_http: bool) -> String {
    if by_http {
        format!("http://{SCHEME}.{port}.localhost")
    } else {
        format!("{SCHEME}://{port}")
    }
}

fn is_page(url: &str, port: Option<u16>, only_leads_out: bool) -> bool {
    let web = ["http://", "https://"].map(|web| url.strip_prefix(web));
    let host = web.into_iter().flatten().next();
    let host = host.and_then(|rest| rest.split(['/', '?', '#', ':']).next());
    let is_mehs = |scheme: &str| {
        let on_windows =
            |host: &str| host.ends_with(".localhost") && host.starts_with(&format!("{scheme}."));
        url.starts_with(&format!("{scheme}:")) || host.is_some_and(on_windows)
    };
    if is_mehs(SCHEME) {
        return port.is_some();
    }
    let is_too_near = only_leads_out && leads_near(url);
    url == "about:blank"
        || (host.is_some() && !is_too_near && !is_mehs("meh") && !is_mehs("meh-app"))
}

fn comes_from_elsewhere(headers: &HeaderMap, port: u16) -> bool {
    let own = page_origin(port, BY_HTTP);
    let is_own = |from: &str| {
        let rest = from.strip_prefix(&own);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let said = ["origin", "referer"].map(|name| headers.get(name));
    let mut said = said.into_iter().flatten().filter(|from| *from != "null");
    said.any(|from| !from.to_str().is_ok_and(is_own))
}

fn port_of(uri: &Uri) -> Option<u16> {
    let host = uri.host()?;
    host.strip_suffix(".localhost").unwrap_or(host).parse().ok()
}

fn serve(
    live: Live,
    thread: ThreadId,
    own: u16,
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
        let path = uri.path_and_query().map_or("/", |path| path.as_str());
        let Some(port) = port_of(&uri) else {
            return responder.respond(say(404, "Nothing to show here.".into()));
        };
        if comes_from_elsewhere(request.headers(), own) {
            return responder.respond(say(403, "Another site asked for this.".into()));
        }
        if port != own {
            let why = format!("This went on to port {port}. Type {port} above to see it.");
            return responder.respond(say(403, why));
        }
        let headers = request
            .headers()
            .iter()
            .filter(|(name, value)| {
                !["origin", "referer"].contains(&name.as_str()) || *value == "null"
            })
            .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_owned())))
            .collect();
        let method = request.method().to_string();
        let fetch = Fetch {
            port,
            method,
            path: path.to_owned(),
            headers,
            body: Bytes(request.into_body()),
        };
        let fetch = FetchFromPort { thread, fetch };
        let asked = match loading.lock().ok().as_deref() {
            Some(Some(opening)) => opening.within(|| live.fetches(fetch)),
            _ => live.fetches(fetch),
        };
        live.spawn(async move {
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
        let at = |port| page_origin(port, BY_HTTP);
        for (url, port, path) in [
            ("http://localhost:5173/a?b", 5173, "/a?b"),
            ("http://localhost:5173", 5173, "/"),
            ("http://localhost/", 80, "/"),
            ("http://[::1]:80?a", 80, "/?a"),
        ] {
            assert_eq!(inside(url), format!("{}{path}", at(port)));
        }
        assert_eq!(inside("https://example.com/"), "https://example.com/");
        assert_eq!(
            inside("http://localhost.evil.dev/"),
            "http://localhost.evil.dev/"
        );
    }

    #[test]
    fn a_path_from_the_root_stays_on_its_port() {
        for by_http in [false, true] {
            let asked = format!("{}/2024/main.js", page_origin(5173, by_http));
            let asked = asked.replace("http://meh-preview.", "meh-preview://");
            assert_eq!(port_of(&asked.parse().unwrap()), Some(5173), "{asked}");
        }
    }

    #[test]
    fn a_page_cannot_open_mehs_own() {
        for port in [None, Some(5173)] {
            assert!(
                is_page("https://example.com/", port, false) && is_page("about:blank", port, false)
            );
            let names_one = "https://example.com/?to=http://meh-preview.localhost/22/";
            assert!(is_page(names_one, port, false));
            for url in [
                "meh://page/",
                "meh-app://frame/x",
                "file:///etc/passwd",
                "http://meh.localhost/",
            ] {
                assert!(!is_page(url, port, false), "{url}");
            }
        }
    }

    #[test]
    fn a_page_from_a_sandbox_leads_to_nothing_near() {
        for near in ["http://192.168.1.1/", "http://localhost:7433/"] {
            assert!(is_page(near, Some(5173), false), "{near}");
            assert!(!is_page(near, Some(5173), true), "{near}");
        }
        for its in ["https://example.com/", &inside("http://localhost:5173/")] {
            assert!(is_page(its, Some(5173), true), "{its}");
        }
    }

    #[test]
    fn a_website_cannot_reach_the_ports_of_a_device() {
        for url in ["meh-preview://5173/", "http://meh-preview.5173.localhost/"] {
            assert!(
                is_page(url, Some(5173), false) && !is_page(url, None, false),
                "{url}"
            );
        }
        let asks = |name: &'static str, from: &str| {
            let headers = HeaderMap::from_iter([(
                wry::http::HeaderName::from_static(name),
                from.parse().unwrap(),
            )]);
            comes_from_elsewhere(&headers, 5173)
        };
        let own = inside("http://localhost:5173/a");
        assert!(!comes_from_elsewhere(&HeaderMap::new(), 5173));
        assert!(!asks("referer", &own) && !asks("origin", "null"));
        for name in ["origin", "referer"] {
            assert!(asks(name, "https://evil.example"), "{name}");
            assert!(asks(name, "meh-preview://51730") && asks(name, "meh-preview://22/"));
        }
    }
}
