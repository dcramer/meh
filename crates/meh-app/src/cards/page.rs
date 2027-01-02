use super::{CardEvent, HEAVY_BYTES, OpenCard, OpenCardArgs, RenderCardCtx, WebSurface, watch};
use crate::{app_state::AppState, panel::Region, shell::Shell, ui};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_app_web::{web::Web, webview_sandbox};
use meh_client::{
    live_sessions::LiveSessions,
    load_trace::{LoadTrace, Screen},
    local_host::LocalHost,
    tabs::{Key, address, local_port},
};
use meh_link::{
    api::{Fetch, threads::FetchFromPort},
    copy::sentence,
    habitat::HabitatKind,
    listen::leads_near,
    pairing::Bytes,
};
use meh_proto::id::ThreadId;
use serde_json::{Value, json};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, Mutex},
};
use wry::{
    RequestAsyncResponder,
    http::{HeaderMap, Response, Uri},
};

const SCHEME: &str = "meh-preview";
const BY_HTTP: bool = cfg!(windows);

type Loading = Arc<Mutex<Option<LoadTrace>>>;

struct PageView {
    thread: ThreadId,
    hub: Entity<AppState>,
    url: String,
    web: Rc<Web>,
    has_crashed: Rc<Cell<bool>>,
    bounds: Region,
    field: Entity<InputState>,
    shown: String,
    trouble: Option<String>,
}

impl EventEmitter<CardEvent> for PageView {}

#[cfg(target_os = "linux")]
fn take_shortcut(
    pressed: &Keystroke,
    view: &WeakEntity<PageView>,
    cx: &AsyncWindowContext,
) -> bool {
    let Some(action) = crate::keys::pressed_outside(pressed) else {
        return false;
    };
    let view = view.clone();
    cx.spawn(async move |cx| {
        let _ = view.update(cx, |_, cx| {
            cx.emit(CardEvent::ReleasePage);
            cx.emit(CardEvent::WebShortcut(action));
        });
    })
    .detach();
    true
}

impl PageView {
    fn new(
        live: LiveSessions,
        hub: Entity<AppState>,
        thread: ThreadId,
        url: String,
        saved: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let lives_in = hub.read(cx).index.thread_habitat(thread);
        let only_leads_out = lives_in != Some(HabitatKind::Worktree);
        let web = Rc::<Web>::default();
        let making = Rc::downgrade(&web);
        let port = local_port(&url);
        let first = saved
            .map(|saved| inside(&saved))
            .filter(|saved| is_page(saved, port, only_leads_out))
            .unwrap_or_else(|| inside(&url));
        let has_crashed = Rc::<Cell<bool>>::default();
        let crashes = has_crashed.clone();
        let loading: Loading = Arc::new(Mutex::new(Some(LoadTrace::of(Screen::Page))));
        let serves = loading.clone();
        cx.spawn_in(window, async move |view, cx| {
            let mut context = None;
            let builder = webview_sandbox::outside(&mut context).with_incognito(true);
            #[cfg(not(target_os = "macos"))]
            let builder = builder.with_background_color((0xff, 0xff, 0xff, 0xff));
            let builder = builder
                .with_devtools(true)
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
            let recovered = crashes.clone();
            let loaded = move || {
                recovered.set(false);
                if let Some(opening) = loading.lock().ok().and_then(|mut it| it.take()) {
                    opening.shown();
                }
            };
            let made = Web::make(&making, cx, builder, loaded, move || crashes.set(true));
            #[cfg(target_os = "linux")]
            if let Some(web) = making.upgrade() {
                let (view, cx) = (view.clone(), cx.clone());
                web.on_unused_key(move |pressed| take_shortcut(pressed, &view, &cx));
            }
            let _ = view.update(cx, |view, cx| match made {
                Ok(()) => cx.notify(),
                Err(error) => {
                    view.trouble = Some(sentence(&error.to_string()));
                    cx.notify();
                }
            });
        })
        .detach();
        let text = shown_address(&hub, thread, &url, cx);
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("A port or a URL")
                .default_value(text.clone())
        });
        cx.subscribe_in(&field, window, |view, field, event, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                let typed = field.read(cx).value().to_string();
                cx.emit(CardEvent::PageNavigated {
                    from: Key::Page(view.url.clone()),
                    to: typed,
                });
            }
        })
        .detach();
        cx.observe_in(&hub, window, Self::follow_device_name)
            .detach();
        Self {
            thread,
            hub,
            url,
            web,
            has_crashed,
            bounds: Rc::default(),
            field,
            shown: text,
            trouble: None,
        }
    }

    fn address_now(&self) -> String {
        let now = self.web.url().unwrap_or_default();
        outside(&now, local_port(&self.url)).unwrap_or_else(|| self.url.clone())
    }

    fn go(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        self.web.go(&inside(&url));
        self.url = url;
        self.show_address(window, cx);
        cx.notify();
    }

    fn show_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = shown_address(&self.hub, self.thread, &self.url, cx);
        let text = self.shown.clone();
        self.field
            .update(cx, |field, cx| field.set_value(text, window, cx));
    }

    fn follow_device_name(
        &mut self,
        hub: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_unedited = self.field.read(cx).value() == self.shown.as_str();
        if is_unedited && shown_address(&hub, self.thread, &self.url, cx) != self.shown {
            self.show_address(window, cx);
        }
    }

    fn render_body(&self, ctx: &RenderCardCtx<'_>, cx: &mut Context<Self>) -> AnyElement {
        if let Some(trouble) = ctx.gateway_trouble.or(self.trouble.as_deref()) {
            return crate::panel::layout::message(ui::quiet(trouble.to_owned(), cx));
        }
        let hub = self.hub.read(cx);
        let worker = hub
            .index
            .threads
            .get(&self.thread)
            .map(|listed| listed.worker);
        let is_here = worker.is_some_and(|worker| hub.is_here(worker));
        let is_sandboxed = hub.index.thread_habitat(self.thread) != Some(HabitatKind::Worktree);
        let opens_elsewhere = is_here || !is_sandboxed || local_port(&self.url).is_none();
        let back = ui::icon_button("page-back", "arrow-left", "Back", ctx.holes, cx)
            .on_click(cx.listener(|view, _, _, _| view.web.run("history.back()")));
        let reload = ui::icon_button("reload", "rotate-cw", "Reload", ctx.holes, cx)
            .on_click(cx.listener(|view, _, _, _| view.web.reload()));
        let out = opens_elsewhere.then(|| {
            let name = "Open in your browser";
            ui::icon_button("page-out", "external-link", name, ctx.holes, cx).on_click(cx.listener(
                |view, _, _, cx| {
                    let (thread, url) = (view.thread, view.address_now());
                    cx.emit(CardEvent::OpenInBrowser { thread, url });
                },
            ))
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
                crate::ui_inspector::field("Address", ui::input(&self.field).aria_label("Address"))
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

pub(crate) struct PageCard {
    entity: Entity<PageView>,
    _watching: [Subscription; 2],
}

impl PageCard {
    pub(crate) fn open(
        thread: ThreadId,
        url: String,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Option<Self> {
        let live = args.hub.read(cx).live()?;
        let saved = args.saved.and_then(|saved| {
            let url = saved.get("url")?.as_str()?;
            Some(url.to_owned())
        });
        let entity = cx.new(|cx| PageView::new(live, args.hub, thread, url, saved, window, cx));
        let _watching = watch(&entity, window, cx);
        Some(Self { entity, _watching })
    }
}

impl OpenCard for PageCard {
    fn state(&self, cx: &App) -> Value {
        json!({ "url": self.entity.read(cx).address_now() })
    }

    fn can_reopen(&self, _cx: &App) -> bool {
        false
    }

    fn memory_bytes(&self, _cx: &App) -> usize {
        HEAVY_BYTES
    }

    fn shown(&mut self, _window: &mut Window, cx: &mut App) {
        let view = self.entity.read(cx);
        if view.has_crashed.take() {
            view.web.reload();
        }
    }

    fn render(
        &mut self,
        ctx: &RenderCardCtx<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.entity.update(cx, |view, cx| view.render_body(ctx, cx))
    }

    fn surface(&self, cx: &App) -> Option<WebSurface> {
        let view = self.entity.read(cx);
        view.trouble.is_none().then(|| WebSurface {
            web: view.web.clone(),
            bounds: view.bounds.clone(),
            names: None,
        })
    }

    fn open_at(&mut self, at: Value, window: &mut Window, cx: &mut App) {
        if let Some(url) = at.as_str() {
            let url = url.to_owned();
            self.entity.update(cx, |view, cx| view.go(url, window, cx));
        }
    }
}

fn shown_address(hub: &Entity<AppState>, thread: ThreadId, url: &str, cx: &App) -> String {
    let host = LocalHost::of_thread(&hub.read(cx).index, thread);
    host.map_or_else(|| address(url).to_owned(), |host| host.address(url))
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

fn outside(now: &str, port: Option<u16>) -> Option<String> {
    let own = port.and_then(|port| Some((port, now.strip_prefix(&page_origin(port, BY_HTTP))?)));
    match own {
        Some((port, path)) => path
            .starts_with('/')
            .then(|| format!("http://localhost:{port}{path}")),
        None => {
            let is_web = now.starts_with("http://") || now.starts_with("https://");
            let is_another_port = now.starts_with(&format!("http://{SCHEME}."));
            (is_web && !is_another_port).then(|| now.to_owned())
        }
    }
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
    live: LiveSessions,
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
            return responder.respond(say(403, "This request came from another site.".into()));
        }
        if port != own {
            let why = format!("Redirected to port {port}. Enter {port} above to open it.");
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
    fn a_page_opens_again_where_somebody_went_in_it() {
        let own = Some(5173);
        for path in ["/", "/orders/42?filter=open#details"] {
            let address = format!("http://localhost:5173{path}");
            assert_eq!(outside(&inside(&address), own), Some(address));
        }
        let elsewhere = "https://example.com/a?b";
        assert_eq!(outside(elsewhere, own).as_deref(), Some(elsewhere));
        assert_eq!(outside(elsewhere, None).as_deref(), Some(elsewhere));
        for nowhere in ["", "about:blank", &inside("http://localhost:51730/")] {
            assert_eq!(outside(nowhere, own), None, "{nowhere}");
        }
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
