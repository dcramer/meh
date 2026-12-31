use crate::{
    page::{InWindow, SandboxedFrame, Serve, WebMessage, frame_origin, render_frame_region},
    panel::Region,
    ui_inspector::InPage,
};
use gpui_kit::*;
use meh_app_web::web::Web;
use meh_client::{
    artifact_bundle::BundleResponse,
    artifact_host::{ArtifactAction, ArtifactBundleServer, ArtifactHost, ArtifactViewInput},
    theme::ThemePalette,
};
use meh_proto::ui::html_page::Platform;
use std::{
    borrow::Cow,
    ops::{Deref, DerefMut},
    rc::Rc,
    time::Duration,
};
use wry::http::Response;

const KEEPS_HOST_FOR: Duration = Duration::from_secs(60);

pub struct ArtifactFrame {
    host: ArtifactHost<InWindow>,
    names: InPage,
}

pub enum ArtifactFrameEvent {
    Action(ArtifactAction),
    Failed(String),
}

impl EventEmitter<ArtifactFrameEvent> for ArtifactFrame {}

impl Deref for ArtifactFrame {
    type Target = ArtifactHost<InWindow>;

    fn deref(&self) -> &Self::Target {
        &self.host
    }
}

impl DerefMut for ArtifactFrame {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.host
    }
}

fn bundle_http_response(resp: Option<BundleResponse>) -> Response<Cow<'static, [u8]>> {
    match resp {
        Some(resp) => Response::builder()
            .status(200)
            .header("Content-Type", resp.mime)
            .header("Content-Security-Policy", resp.csp)
            .header("X-Content-Type-Options", "nosniff")
            .header("Cache-Control", "no-store")
            .header("Referrer-Policy", "no-referrer")
            .header("Access-Control-Allow-Origin", "*")
            .body(resp.body.into())
            .unwrap_or_default(),
        None => Response::builder()
            .status(404)
            .header("Content-Type", "text/plain; charset=utf-8")
            .header("Content-Security-Policy", "default-src 'none'; sandbox")
            .header("X-Content-Type-Options", "nosniff")
            .header("Cache-Control", "no-store")
            .header("Referrer-Policy", "no-referrer")
            .body(Cow::Borrowed(b"Not here." as &[u8]))
            .unwrap_or_default(),
    }
}

fn serve_artifact(server: ArtifactBundleServer) -> Serve {
    Box::new(move |_, request, responder| {
        let dest_doc = request
            .headers()
            .get("sec-fetch-dest")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|dest| {
                dest.eq_ignore_ascii_case("document") || dest.eq_ignore_ascii_case("iframe")
            });
        let accept_html = request.headers().get("sec-fetch-dest").is_none()
            && request
                .headers()
                .get("accept")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|accept| accept.to_ascii_lowercase().contains("text/html"));
        let is_doc_nav = dest_doc || accept_html;
        let resp = server.serve(request.uri().path(), is_doc_nav);
        responder.respond(bundle_http_response(resp));
    })
}

impl ArtifactFrame {
    fn new(on_panel: bool, window: &Window, cx: &mut App) -> Entity<Self> {
        let host = ArtifactHost::new(InWindow::default(), frame_origin(), Platform::Desktop);
        let web = Rc::downgrade(&host.view().web);
        let key = host.view().key.clone();
        let serve = serve_artifact(host.server());
        let names = InPage::default();
        let frame = cx.new(|_| Self {
            host,
            names: names.clone(),
        });
        SandboxedFrame {
            web,
            key,
            names,
            frame: serve,
            on_panel,
        }
        .spawn(
            frame.downgrade(),
            window,
            cx,
            |_, why, cx| cx.emit(ArtifactFrameEvent::Failed(why)),
            Self::receive,
        );
        frame
    }

    fn receive(&mut self, message: &WebMessage, cx: &mut Context<Self>) {
        match message {
            WebMessage::Posted(message) => {
                let before = (self.host.is_visible(), self.host.problem());
                let action = self.host.handle_message(message);
                let is_the_same = before == (self.host.is_visible(), self.host.problem());
                if action.is_none() && is_the_same {
                    return;
                }
                if let Some(action) = action {
                    cx.emit(ArtifactFrameEvent::Action(action));
                }
            }
            WebMessage::Crashed => {
                tracing::error!("an artifact frame crashed");
                self.host.crashed();
            }
        }
        cx.notify();
    }

    fn web(&self) -> Rc<Web> {
        self.host.view().web.clone()
    }
}

pub enum ArtifactViewEvent {
    Action {
        frame: WeakEntity<ArtifactFrame>,
        action: ArtifactAction,
    },
}

impl EventEmitter<ArtifactViewEvent> for ArtifactView {}

struct Mounted {
    frame: Entity<ArtifactFrame>,
    _watching: [Subscription; 2],
}

#[derive(Default)]
pub struct ArtifactView {
    mounted: Option<Mounted>,
    region: Region,
    failed: Option<String>,
    paused: bool,
    on_panel: bool,
    unloading: Option<Task<()>>,
}

impl ArtifactView {
    pub fn new(on_panel: bool, cx: &mut App) -> Entity<Self> {
        cx.new(|_| Self {
            on_panel,
            ..Self::default()
        })
    }

    pub fn webs(&self, cx: &App) -> Option<(Rc<Web>, Region)> {
        let mounted = self.mounted.as_ref()?;
        Some((mounted.frame.read(cx).web(), self.region.clone()))
    }

    pub fn names(&self, cx: &App) -> Option<(InPage, Region, Option<String>)> {
        let frame = self.mounted.as_ref()?.frame.read(cx);
        frame
            .is_visible()
            .then(|| (frame.names.clone(), self.region.clone(), None))
    }

    pub fn with_host<T>(
        &self,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut ArtifactHost<InWindow>) -> T,
    ) -> Option<T> {
        let frame = &self.mounted.as_ref()?.frame;
        Some(frame.update(cx, |frame, _| run(&mut frame.host)))
    }

    pub fn set_on_panel(&mut self, on_panel: bool, cx: &mut Context<Self>) {
        self.on_panel = on_panel;
        if let Some(mounted) = &self.mounted {
            let colours = crate::theme::look(cx).its.colours;
            let background = if on_panel { colours.panel } else { colours.ink };
            mounted
                .frame
                .read(cx)
                .web()
                .set_background(crate::page::colour_rgba(background));
        }
    }

    pub fn set_look(&mut self, palette: &ThemePalette, cx: &mut Context<Self>) {
        if let Some(mounted) = &self.mounted {
            mounted
                .frame
                .update(cx, |frame, _| frame.host.set_look(palette));
        }
    }

    pub fn set_covered(&mut self, is_covered: bool, scrim: Option<String>, cx: &mut Context<Self>) {
        if let Some(mounted) = &self.mounted {
            mounted.frame.update(cx, |frame, _| {
                frame.host.set_covered_with_scrim(is_covered, scrim)
            });
        }
    }

    pub fn pause(&mut self, cx: &mut Context<Self>) {
        let was_paused = self.paused;
        self.paused = true;
        self.region.set(None);
        if let Some(mounted) = &self.mounted {
            let web = mounted.frame.read(cx).web();
            web.place(None, &[], 1.0, 1.0);
            mounted.frame.update(cx, |frame, _| frame.host.pause());
        }
        if was_paused && self.unloading.is_some() {
            return;
        }
        self.unloading = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(KEEPS_HOST_FOR).await;
            let _ = this.update(cx, |view, cx| {
                if view.paused {
                    view.unload(cx);
                }
            });
        }));
    }

    pub fn resume(&mut self, cx: &mut Context<Self>) {
        self.paused = false;
        self.unloading = None;
        if let Some(mounted) = &self.mounted {
            mounted.frame.update(cx, |frame, _| frame.host.resume());
        }
    }

    pub fn unload(&mut self, cx: &mut Context<Self>) {
        self.unloading = None;
        self.region.set(None);
        if let Some(mounted) = self.mounted.take() {
            let web = mounted.frame.read(cx).web();
            web.place(None, &[], 1.0, 1.0);
            mounted.frame.update(cx, |frame, _| frame.host.unload());
            web.let_go();
        }
        cx.notify();
    }

    pub fn recreate_web(&mut self, cx: &mut Context<Self>) {
        self.unloading = None;
        self.failed = None;
        self.region.set(None);
        if let Some(mounted) = self.mounted.take() {
            let web = mounted.frame.read(cx).web();
            web.place(None, &[], 1.0, 1.0);
            mounted.frame.update(cx, |frame, _| frame.host.unload());
            web.let_go();
        }
        cx.notify();
    }

    pub fn start_eval(
        &mut self,
        eval_id: String,
        script: String,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let mounted = self.mounted.as_ref().ok_or("frame is not mounted")?;
        mounted
            .frame
            .update(cx, |frame, _| frame.host.start_eval(eval_id, script))
    }

    pub fn cancel_eval(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let mounted = self.mounted.as_ref()?;
        mounted
            .frame
            .update(cx, |frame, _| frame.host.cancel_eval())
    }

    pub fn displayed_version(&self, cx: &App) -> Option<u64> {
        self.mounted
            .as_ref()
            .and_then(|mounted| mounted.frame.read(cx).host.displayed_version())
    }

    pub fn active_eval_id(&self, cx: &App) -> Option<String> {
        self.mounted.as_ref().and_then(|mounted| {
            mounted
                .frame
                .read(cx)
                .host
                .active_eval_id()
                .map(str::to_owned)
        })
    }

    pub fn is_request_current(
        &self,
        req: meh_client::artifact_host::ArtifactRequestRef,
        cx: &App,
    ) -> bool {
        self.mounted
            .as_ref()
            .is_some_and(|mounted| mounted.frame.read(cx).host.is_request_current(req))
    }

    pub fn begin_capture(&mut self, cx: &mut Context<Self>) {
        if let Some(mounted) = &self.mounted {
            mounted
                .frame
                .update(cx, |frame, _| frame.host.begin_capture());
        }
    }

    pub fn end_capture(&mut self, cx: &mut Context<Self>) {
        if let Some(mounted) = &self.mounted {
            mounted
                .frame
                .update(cx, |frame, _| frame.host.end_capture());
        }
    }

    pub fn snapshot_png(
        &self,
        cx: &App,
    ) -> Option<futures_channel::oneshot::Receiver<Result<Vec<u8>, String>>> {
        let mounted = self.mounted.as_ref()?;
        Some(mounted.frame.read(cx).web().snapshot_png())
    }

    pub fn show(
        &mut self,
        input: ArtifactViewInput,
        palette: &ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.unloading = None;
        let frame = self.ensure_frame(window, cx);
        frame.update(cx, |frame, _| {
            frame.host.set_look(palette);
            frame.host.show(input);
        });
        cx.notify();
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if let Some(mounted) = &self.mounted {
            mounted.frame.update(cx, |frame, _| frame.host.reload());
        }
    }

    pub fn problem(&self, cx: &App) -> Option<String> {
        if let Some(failed) = &self.failed {
            return Some(failed.clone());
        }
        self.mounted
            .as_ref()
            .and_then(|m| m.frame.read(cx).host.problem().map(str::to_owned))
    }

    pub fn is_visible(&self, cx: &App) -> bool {
        self.mounted
            .as_ref()
            .is_some_and(|m| m.frame.read(cx).host.is_visible())
    }

    fn ensure_frame(&mut self, window: &Window, cx: &mut Context<Self>) -> Entity<ArtifactFrame> {
        if let Some(mounted) = &self.mounted {
            return mounted.frame.clone();
        }
        let frame = ArtifactFrame::new(self.on_panel, window, cx);
        let weak = frame.downgrade();
        let events = cx.subscribe(&frame, move |this, _, event, cx| match event {
            ArtifactFrameEvent::Action(action) => {
                cx.emit(ArtifactViewEvent::Action {
                    frame: weak.clone(),
                    action: action.clone(),
                });
            }
            ArtifactFrameEvent::Failed(why) => {
                this.failed = Some(why.clone());
                cx.notify();
            }
        });
        let changed = cx.observe(&frame, |_, _, cx| cx.notify());
        self.mounted = Some(Mounted {
            frame: frame.clone(),
            _watching: [events, changed],
        });
        frame
    }

    pub fn render(&self) -> AnyElement {
        render_frame_region(&self.region)
    }
}
