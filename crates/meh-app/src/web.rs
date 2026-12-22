use gpui_kit::*;
use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
use std::{
    cell::{Cell, OnceCell, RefCell},
    mem::ManuallyDrop,
    rc::Weak,
};
use wry::{
    Rect, WebView, WebViewBuilder,
    dpi::{PhysicalPosition, PhysicalSize},
};

#[cfg(any(target_os = "macos", test))]
#[path = "web/around.rs"]
mod around;
#[cfg(target_os = "linux")]
pub mod clipboard;

#[derive(Clone, Debug, Default, PartialEq)]
struct Shape {
    visible: bool,
    origin: (i32, i32),
    size: (u32, u32),
    holes: Vec<(i32, i32, u32, u32)>,
}

struct Parent(RawWindowHandle);

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Ok(unsafe { WindowHandle::borrow_raw(self.0) })
    }
}

struct Made {
    view: ManuallyDrop<WebView>,
    cutter: cutter::Cutter,
}

impl Made {
    fn go(&self, url: &str) {
        if let Err(error) = self.view.load_url(url) {
            meh_telemetry::report!(error, "the conversation page couldn't open something");
        }
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        cutter::take_down(|| unsafe { ManuallyDrop::drop(&mut self.view) });
    }
}

#[derive(Default)]
pub struct Web {
    made: OnceCell<Made>,
    goes_to: RefCell<Option<String>>,
    shape: RefCell<Shape>,
    scale: Cell<f32>,
}

impl Web {
    pub fn make(
        web: &Weak<Self>,
        cx: &mut AsyncWindowContext,
        builder: WebViewBuilder<'_>,
    ) -> anyhow::Result<()> {
        if web.strong_count() == 0 {
            return Ok(());
        }
        let parent = cx.update(|window, _| {
            HasWindowHandle::window_handle(window).map(|handle| Parent(handle.as_raw()))
        })??;
        let nowhere = Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: PhysicalSize::new(1, 1).into(),
        };
        let builder = builder.with_bounds(nowhere).with_focused(false);
        let (view, cutter) = cutter::build(&parent, builder)?;
        cutter.show(&view, false, &[]);
        let made = Made {
            view: ManuallyDrop::new(view),
            cutter,
        };
        if let Some(web) = web.upgrade() {
            if let Some(url) = web.goes_to.take() {
                made.go(&url);
            }
            let _ = web.made.set(made);
        }
        Ok(())
    }

    pub fn run(&self, script: &str) {
        let Some(made) = self.made.get() else { return };
        if let Err(error) = made.view.evaluate_script(script) {
            meh_telemetry::report!(error, "the conversation page didn't take a message");
        }
    }

    pub fn go(&self, url: &str) {
        match self.made.get() {
            Some(made) => made.go(url),
            None => drop(self.goes_to.replace(Some(url.to_owned()))),
        }
    }

    pub fn reload(&self) {
        if let Some(made) = self.made.get() {
            let _ = made.view.reload();
        }
    }

    pub fn let_go(&self) {
        if let Some(made) = self.made.get() {
            made.cutter.let_go(&made.view);
        }
    }

    pub fn place(
        &self,
        bounds: Option<Bounds<Pixels>>,
        over: &[Bounds<Pixels>],
        scale: f32,
        zoom: f32,
    ) {
        let Some(Made { view, cutter }) = self.made.get() else {
            return;
        };
        let physical = |value: Pixels| (f32::from(value) * scale).round() as i32;
        let shape = match bounds {
            Some(bounds) if bounds.size.width > px(1.) && bounds.size.height > px(1.) => {
                let holes = over
                    .iter()
                    .filter(|hole| hole.intersects(&bounds))
                    .map(|hole| {
                        let at = hole.origin - bounds.origin;
                        (
                            physical(at.x),
                            physical(at.y),
                            physical(hole.size.width) as u32,
                            physical(hole.size.height) as u32,
                        )
                    });
                Shape {
                    visible: true,
                    origin: (physical(bounds.origin.x), physical(bounds.origin.y)),
                    size: (
                        physical(bounds.size.width) as u32,
                        physical(bounds.size.height) as u32,
                    ),
                    holes: holes.collect(),
                }
            }
            _ => Shape {
                visible: false,
                ..self.shape.borrow().clone()
            },
        };
        if self.scale.get() != scale {
            self.scale.set(scale);
            let _ = view.zoom(cutter::zoom(scale, zoom));
        }
        let was = self.shape.replace(shape.clone());
        if was == shape {
            return;
        }
        if shape.visible && (was.origin, was.size) != (shape.origin, shape.size) {
            let position = PhysicalPosition::new(shape.origin.0, shape.origin.1).into();
            let size = PhysicalSize::new(shape.size.0, shape.size.1).into();
            let _ = view.set_bounds(Rect { position, size });
        }
        let resized = shape.visible && was.size != shape.size;
        if resized || (was.visible, &was.holes) != (shape.visible, &shape.holes) {
            cutter.show(view, shape.visible, &shape.holes);
        }
    }
}

#[cfg(target_os = "linux")]
mod cutter {
    use super::*;
    use gtk::{glib::object::IsA, prelude::WidgetExt as _};
    use raw_window_handle::XlibWindowHandle;
    use wry::WebViewExtUnix as _;
    use x11rb::{
        connection::Connection,
        protocol::{
            shape::{ConnectionExt as _, SK, SO},
            xproto::{ClipOrdering, ConnectionExt as _, InputFocus, Rectangle},
        },
        rust_connection::RustConnection,
    };

    pub struct Cutter {
        x: RustConnection,
        parent: u32,
        child: u32,
    }

    pub fn build(
        parent: &Parent,
        builder: WebViewBuilder<'_>,
    ) -> anyhow::Result<(WebView, Cutter)> {
        let parent = match parent.0 {
            RawWindowHandle::Xcb(handle) => handle.window.get(),
            RawWindowHandle::Xlib(handle) => u32::try_from(handle.window)?,
            _ => anyhow::bail!("meh needs X11, or XWayland, to show conversations"),
        };
        let (x, _) = x11rb::connect(None)?;
        let children = |x: &RustConnection| anyhow::Ok(x.query_tree(parent)?.reply()?.children);
        let before = children(&x)?;
        let view = builder.build_as_child(&Parent(XlibWindowHandle::new(parent.into()).into()))?;
        gtk::gdk::Display::default().inspect(gtk::gdk::Display::sync);
        let child = children(&x)?.into_iter().find(|id| !before.contains(id));
        let child = child.ok_or_else(|| anyhow::anyhow!("the web view has no window"))?;
        listen(&view.webview(), false);
        view.webview().connect_button_press_event(|view, _| {
            listen(view, true);
            gtk::glib::Propagation::Proceed
        });
        Ok((view, Cutter { x, parent, child }))
    }

    pub fn take_down(drop: impl FnOnce()) {
        gtk::gdk::error_trap_push();
        drop();
        for _ in 0..50 {
            if !gtk::events_pending() {
                break;
            }
            gtk::main_iteration_do(false);
        }
        gtk::gdk::Display::default().inspect(gtk::gdk::Display::sync);
        gtk::gdk::error_trap_pop_ignored();
    }

    pub fn zoom(scale: f32, _: f32) -> f64 {
        scale.into()
    }

    fn listen(view: &impl IsA<gtk::Widget>, wanted: bool) {
        let keys = gtk::gdk::EventMask::KEY_PRESS_MASK | gtk::gdk::EventMask::KEY_RELEASE_MASK;
        if let Some(window) = view.window() {
            let mut events = window.events();
            events.set(keys, wanted);
            window.set_events(events);
        }
    }

    impl Cutter {
        pub fn let_go(&self, view: &WebView) {
            listen(&view.webview(), false);
            let back = || -> anyhow::Result<()> {
                let mut has = self.x.get_input_focus()?.reply()?.focus;
                while has != self.child {
                    if has <= 1 || has == self.parent {
                        return Ok(());
                    }
                    has = self.x.query_tree(has)?.reply()?.parent;
                }
                self.x
                    .set_input_focus(InputFocus::PARENT, self.parent, x11rb::CURRENT_TIME)?;
                Ok(self.x.flush()?)
            };
            if let Err(error) = back() {
                meh_telemetry::report!(
                    error,
                    "couldn't take the keyboard back from the conversation"
                );
            }
        }

        pub fn show(&self, view: &WebView, visible: bool, holes: &[(i32, i32, u32, u32)]) {
            let all = Rectangle {
                x: 0,
                y: 0,
                width: 32767,
                height: 32767,
            };
            let whole = if visible { vec![all] } else { vec![] };
            let holes: Vec<_> = holes
                .iter()
                .map(|&(x, y, width, height)| Rectangle {
                    x: x.clamp(-32768, 32767) as i16,
                    y: y.clamp(-32768, 32767) as i16,
                    width: width.min(65535) as u16,
                    height: height.min(65535) as u16,
                })
                .collect();
            let cut = || -> anyhow::Result<()> {
                for kind in [SK::BOUNDING, SK::INPUT] {
                    let (order, child) = (ClipOrdering::UNSORTED, self.child);
                    self.x
                        .shape_rectangles(SO::SET, kind, order, child, 0, 0, &whole)?;
                    if !holes.is_empty() {
                        self.x
                            .shape_rectangles(SO::SUBTRACT, kind, order, child, 0, 0, &holes)?;
                    }
                }
                self.x.get_input_focus()?.reply()?;
                view.webview().queue_draw();
                Ok(())
            };
            if let Err(error) = cut() {
                meh_telemetry::report!(error, "couldn't make room over the conversation");
            }
        }
    }
}

#[cfg(windows)]
mod cutter {
    use super::*;
    use windows::Win32::{
        Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, HRGN, RGN_DIFF, SetWindowRgn},
        UI::WindowsAndMessaging::PostQuitMessage,
    };
    use wry::WebViewExtWindows as _;

    pub struct Cutter;

    pub fn take_down(drop: impl FnOnce()) {
        drop();
    }

    pub fn build(
        parent: &Parent,
        builder: WebViewBuilder<'_>,
    ) -> anyhow::Result<(WebView, Cutter)> {
        let built = builder.build_as_child(parent);
        if let Err(wry::Error::WebView2Error(webview2_com::Error::TaskCanceled)) = &built {
            unsafe { PostQuitMessage(0) };
        }
        Ok((built?, Cutter))
    }

    pub fn zoom(_: f32, zoom: f32) -> f64 {
        zoom.into()
    }

    impl Cutter {
        pub fn let_go(&self, view: &WebView) {
            let _ = view.focus_parent();
        }

        pub fn show(&self, view: &WebView, visible: bool, holes: &[(i32, i32, u32, u32)]) {
            unsafe {
                let region = (!holes.is_empty()).then(|| {
                    let all = CreateRectRgn(0, 0, 32767, 32767);
                    for &(x, y, width, height) in holes {
                        let (right, bottom) = (x + width as i32, y + height as i32);
                        let hole = CreateRectRgn(x, y, right, bottom);
                        CombineRgn(Some(all), Some(all), Some(hole), RGN_DIFF);
                        let _ = DeleteObject(hole.into());
                    }
                    all
                });
                if SetWindowRgn(view.hwnd(), region, true) == 0 {
                    tracing::error!("couldn't make room over the conversation");
                    let _ = region.map(|region: HRGN| DeleteObject(region.into()));
                }
            }
            let _ = view.set_visible(visible);
        }
    }
}

#[cfg(target_os = "macos")]
mod cutter {
    use super::{
        around::{Area, around},
        *,
    };
    use anyhow::Context as _;
    use objc2::{
        DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
    };
    use objc2_app_kit::{NSAutoresizingMaskOptions, NSResponder, NSView};
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_core_graphics::CGMutablePath;
    use objc2_foundation::NSObject;
    use objc2_quartz_core::CAShapeLayer;
    use std::cell::RefCell;
    use wry::WebViewExtMacOS as _;

    define_class!(
        #[unsafe(super(NSView, NSResponder, NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "MehPageHolder"]
        #[ivars = RefCell<Vec<CGRect>>]
        struct Holder;

        impl Holder {
            #[unsafe(method_id(hitTest:))]
            fn hit_test(&self, point: CGPoint) -> Option<Retained<NSView>> {
                let hit: Option<Retained<NSView>> = unsafe { msg_send![super(self), hitTest: point] };
                self.past_holes(point, hit)
            }
        }
    );

    impl Holder {
        fn past_holes(
            &self,
            point: CGPoint,
            hit: Option<Retained<NSView>>,
        ) -> Option<Retained<NSView>> {
            let own: &NSView = self;
            let hit = hit.filter(|view| !std::ptr::eq(&**view, own))?;
            let superview = unsafe { self.superview() };
            let here = self.convertPoint_fromView(point, superview.as_deref());
            let in_hole = self
                .ivars()
                .borrow()
                .iter()
                .any(|hole| area(*hole).has(here.x, here.y));
            (!in_hole).then_some(hit)
        }
    }

    fn area(rect: CGRect) -> Area {
        Area {
            left: rect.origin.x,
            top: rect.origin.y,
            right: rect.origin.x + rect.size.width,
            bottom: rect.origin.y + rect.size.height,
        }
    }

    fn rect(area: Area) -> CGRect {
        CGRect::new(
            CGPoint::new(area.left, area.top),
            CGSize::new(area.right - area.left, area.bottom - area.top),
        )
    }

    pub struct Cutter {
        holder: Retained<Holder>,
    }

    pub fn take_down(drop: impl FnOnce()) {
        drop();
    }

    pub fn build(
        parent: &Parent,
        builder: WebViewBuilder<'_>,
    ) -> anyhow::Result<(WebView, Cutter)> {
        let view = builder.build_as_child(parent)?;
        let page = view.webview();
        let main =
            MainThreadMarker::new().context("the conversation page needs the main thread")?;
        let parent =
            unsafe { page.superview() }.context("the conversation page has no window to be in")?;
        let holder = Holder::alloc(main).set_ivars(RefCell::default());
        let holder: Retained<Holder> =
            unsafe { msg_send![super(holder), initWithFrame: parent.bounds()] };
        holder.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        parent.addSubview(&holder);
        page.removeFromSuperview();
        holder.addSubview(&page);
        page.setWantsLayer(true);
        Ok((view, Cutter { holder }))
    }

    pub fn zoom(_: f32, zoom: f32) -> f64 {
        zoom.into()
    }

    impl Drop for Cutter {
        fn drop(&mut self) {
            self.holder.removeFromSuperview();
        }
    }

    impl Cutter {
        pub fn let_go(&self, view: &WebView) {
            let _ = view.focus_parent();
        }

        pub fn show(&self, view: &WebView, visible: bool, holes: &[(i32, i32, u32, u32)]) {
            let page = view.webview();
            page.setHidden(!visible);
            let frame = page.frame();
            let point = page.convertSizeFromBacking(CGSize::new(1.0, 1.0)).width;
            let in_holder: Vec<CGRect> = holes
                .iter()
                .map(|&(x, y, width, height)| {
                    let size = CGSize::new(f64::from(width) * point, f64::from(height) * point);
                    let top = f64::from(y) * point;
                    let from_top = frame.origin.y + frame.size.height - top - size.height;
                    let y = if self.holder.isFlipped() {
                        frame.origin.y + top
                    } else {
                        from_top
                    };
                    CGRect::new(CGPoint::new(frame.origin.x + f64::from(x) * point, y), size)
                })
                .collect();
            let Some(layer) = page.layer() else {
                *self.holder.ivars().borrow_mut() = in_holder;
                return;
            };
            if in_holder.is_empty() {
                unsafe { layer.setMask(None) };
            } else {
                let bounds = layer.bounds();
                let in_page: Vec<Area> = in_holder
                    .iter()
                    .map(|hole| area(page.convertRect_fromView(*hole, Some(&self.holder))))
                    .collect();
                let path = CGMutablePath::new();
                for shown in around(area(bounds), &in_page) {
                    unsafe { CGMutablePath::add_rect(Some(&path), std::ptr::null(), rect(shown)) };
                }
                let mask = CAShapeLayer::new();
                mask.setFrame(bounds);
                mask.setPath(Some(&path));
                unsafe { layer.setMask(Some(&mask)) };
            }
            *self.holder.ivars().borrow_mut() = in_holder;
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod cutter {
    use super::*;

    pub struct Cutter;

    pub fn take_down(drop: impl FnOnce()) {
        drop();
    }

    pub fn build(
        parent: &Parent,
        builder: WebViewBuilder<'_>,
    ) -> anyhow::Result<(WebView, Cutter)> {
        Ok((builder.build_as_child(parent)?, Cutter))
    }

    pub fn zoom(_: f32, zoom: f32) -> f64 {
        zoom.into()
    }

    impl Cutter {
        pub fn let_go(&self, view: &WebView) {
            let _ = view.focus_parent();
        }

        pub fn show(&self, view: &WebView, visible: bool, holes: &[(i32, i32, u32, u32)]) {
            let _ = view.set_visible(visible && holes.is_empty());
        }
    }
}

#[cfg(target_os = "linux")]
pub fn start(cx: &App) -> anyhow::Result<()> {
    use gtk::{glib::object::CastNone as _, prelude::GtkSettingsExt as _};
    use std::time::{Duration, Instant};
    const BUSY: Duration = Duration::from_millis(6);
    const IDLE: Duration = Duration::from_millis(40);
    const UNSCALED_DPI: i32 = 96 * 1024;
    gtk::gdk::set_allowed_backends("x11");
    gtk::init()?;
    let display = gtk::gdk::Display::default().and_downcast::<gdkx11::X11Display>();
    display.inspect(|display| display.set_window_scale(1));
    let settings = gtk::Settings::default();
    settings.inspect(|settings| settings.set_gtk_xft_dpi(UNSCALED_DPI));
    cx.spawn(async move |cx| {
        let mut last = Instant::now();
        loop {
            let wait = if last.elapsed() < Duration::from_secs(1) {
                BUSY
            } else {
                IDLE
            };
            cx.background_executor().timer(wait).await;
            let until = Instant::now() + Duration::from_millis(8);
            while gtk::events_pending() && Instant::now() < until {
                gtk::main_iteration_do(false);
                last = Instant::now();
            }
        }
    })
    .detach();
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn start(_: &App) -> anyhow::Result<()> {
    Ok(())
}
