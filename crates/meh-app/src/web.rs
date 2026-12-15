//! A web view inside the window: one for the conversation, and one for Preview.
//!
//! On Linux and Windows it's a window of its own, laid over what GPUI draws. So where a
//! menu or a notice has to be seen on top of it, that part is cut out of it. Everything
//! about that is in this file.

use gpui_kit::*;
use std::{cell::RefCell, mem::ManuallyDrop, rc::Rc};
use wry::{
    Rect, WebView, WebViewBuilder,
    dpi::{PhysicalPosition, PhysicalSize},
};

/// Where it is, and what's left out of it. Physical pixels.
#[derive(Clone, Debug, Default, PartialEq)]
struct Shape {
    visible: bool,
    origin: (i32, i32),
    size: (u32, u32),
    holes: Vec<(i32, i32, u32, u32)>,
}

pub struct Web {
    view: ManuallyDrop<WebView>,
    shape: RefCell<Shape>,
    scale: std::cell::Cell<f32>,
    cutter: cutter::Cutter,
}

impl Web {
    pub fn new(window: &Window, builder: WebViewBuilder<'_>) -> anyhow::Result<Rc<Self>> {
        // It's placed when it's first drawn.
        let nowhere = Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: PhysicalSize::new(1, 1).into(),
        };
        let builder = builder.with_bounds(nowhere).with_focused(false);
        let (view, cutter) = cutter::build(window, builder)?;
        cutter.show(&view, false, &[]);
        let view = ManuallyDrop::new(view);
        Ok(Rc::new(Self {
            view,
            shape: RefCell::default(),
            scale: std::cell::Cell::new(0.),
            cutter,
        }))
    }

    pub fn run(&self, script: &str) {
        if let Err(error) = self.view.evaluate_script(script) {
            tracing::error!("exception.message" = %error, "the conversation page didn't take a message");
        }
    }

    pub fn go(&self, url: &str) {
        if let Err(error) = self.view.load_url(url) {
            tracing::error!("exception.message" = %error, "the conversation page couldn't open something");
        }
    }

    pub fn reload(&self) {
        let _ = self.view.reload();
    }

    /// Give the keyboard back to GPUI, which can't take it from another window.
    pub fn let_go(&self) {
        self.cutter.let_go(&self.view);
    }

    /// Call with every frame. Does nothing unless something moved.
    pub fn place(&self, bounds: Option<Bounds<Pixels>>, over: &[Bounds<Pixels>], scale: f32) {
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
            let _ = self.view.zoom(cutter::zoom(scale));
        }
        let was = self.shape.replace(shape.clone());
        if was == shape {
            return;
        }
        if shape.visible && (was.origin, was.size) != (shape.origin, shape.size) {
            let position = PhysicalPosition::new(shape.origin.0, shape.origin.1).into();
            let size = PhysicalSize::new(shape.size.0, shape.size.1).into();
            let _ = self.view.set_bounds(Rect { position, size });
        }
        if (was.visible, &was.holes) != (shape.visible, &shape.holes) {
            self.cutter.show(&self.view, shape.visible, &shape.holes);
        }
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        // SAFETY: nothing uses it after this.
        cutter::take_down(|| unsafe { ManuallyDrop::drop(&mut self.view) });
    }
}

#[cfg(target_os = "linux")]
mod cutter {
    use super::*;
    use gtk::{glib::object::IsA, prelude::WidgetExt as _};
    use raw_window_handle::{
        HandleError, HasWindowHandle, RawWindowHandle, WindowHandle, XlibWindowHandle,
    };
    use wry::WebViewExtUnix as _;
    use x11rb::{
        connection::Connection,
        protocol::{
            shape::{ConnectionExt as _, SK, SO},
            xproto::{ClipOrdering, ConnectionExt as _, InputFocus, Rectangle},
        },
        rust_connection::RustConnection,
    };

    /// Shapes the web view's own X window. X then draws GPUI's window through the holes,
    /// and gives it the clicks there.
    pub struct Cutter {
        x: RustConnection,
        parent: u32,
        child: u32,
    }

    /// GPUI names its window the XCB way and wry wants the Xlib way. It's one number.
    struct Xlib(XlibWindowHandle);

    impl HasWindowHandle for Xlib {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            // SAFETY: the web view belongs to a view in this window, so it goes first.
            Ok(unsafe { WindowHandle::borrow_raw(self.0.into()) })
        }
    }

    pub fn build(
        window: &Window,
        builder: WebViewBuilder<'_>,
    ) -> anyhow::Result<(WebView, Cutter)> {
        let parent = match HasWindowHandle::window_handle(window)?.as_raw() {
            RawWindowHandle::Xcb(handle) => handle.window.get(),
            RawWindowHandle::Xlib(handle) => u32::try_from(handle.window)?,
            _ => anyhow::bail!("meh needs X11, or XWayland, to show conversations"),
        };
        let (x, _) = x11rb::connect(None)?;
        let children = |x: &RustConnection| anyhow::Ok(x.query_tree(parent)?.reply()?.children);
        let before = children(&x)?;
        let view = builder.build_as_child(&Xlib(XlibWindowHandle::new(parent.into())))?;
        // wry doesn't say which window it made. Asking through its own connection
        // means its request has arrived.
        gtk::gdk::Display::default().inspect(gtk::gdk::Display::sync);
        let child = children(&x)?.into_iter().find(|id| !before.contains(id));
        let child = child.ok_or_else(|| anyhow::anyhow!("the web view has no window"))?;
        listen(&view.webview(), false);
        // Keys are for it once you've clicked in it, until something else is clicked.
        view.webview().connect_button_press_event(|view, _| {
            listen(view, true);
            gtk::glib::Propagation::Proceed
        });
        Ok((view, Cutter { x, parent, child }))
    }

    /// Its X window goes with the window it's in, or wry destroys it, and GTK finds out
    /// only afterwards. To GTK that's an error that ends the program.
    pub fn take_down(drop: impl FnOnce()) {
        gtk::gdk::error_trap_push();
        drop();
        // wry only asks GTK to close its side, which happens on GTK's next turns.
        for _ in 0..50 {
            if !gtk::events_pending() {
                break;
            }
            gtk::main_iteration_do(false);
        }
        gtk::gdk::Display::default().inspect(gtk::gdk::Display::sync);
        gtk::gdk::error_trap_pop_ignored();
    }

    /// GTK only scales by whole numbers and GPUI by any, so the page is zoomed to match.
    pub fn zoom(scale: f32) -> f64 {
        let whole = gtk::gdk::Display::default()
            .and_then(|d| d.monitor(0))
            .map_or(1, |m| {
                use gtk::gdk::prelude::MonitorExt;
                m.scale_factor()
            });
        f64::from(scale) / f64::from(whole.max(1))
    }

    /// X gives keys to the window under the pointer, if it's inside the one that has the
    /// keyboard. So with the pointer resting on the conversation, what you type in the
    /// composer would go to the page. It doesn't while the page isn't asking for keys.
    fn listen(view: &impl IsA<gtk::Widget>, wanted: bool) {
        let keys = gtk::gdk::EventMask::KEY_PRESS_MASK | gtk::gdk::EventMask::KEY_RELEASE_MASK;
        // This is WebKit's own window. The one around it asks for nothing, and has to stay
        // that way: GDK doesn't tell X when a window goes back to that.
        if let Some(window) = view.window() {
            let mut events = window.events();
            events.set(keys, wanted);
            window.set_events(events);
        }
    }

    impl Cutter {
        /// wry's own way gives the keyboard to a window of GTK's. This gives it to GPUI's,
        /// and only if the web view has it: it could be another program's by now.
        pub fn let_go(&self, view: &WebView) {
            listen(&view.webview(), false);
            let back = || -> anyhow::Result<()> {
                let mut has = self.x.get_input_focus()?.reply()?.focus;
                // The page's own window is somewhere inside.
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
                tracing::error!("exception.message" = %error, "couldn't take the keyboard back from the conversation");
            }
        }

        /// Hiding is cutting all of it away. GTK never finds out: once told to hide, it
        /// stops drawing this window for good.
        pub fn show(&self, view: &WebView, visible: bool, holes: &[(i32, i32, u32, u32)]) {
            // Larger than any window, so resizing doesn't have to shape it again.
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
                // An answer means it's been done.
                self.x.get_input_focus()?.reply()?;
                // X says what's uncovered, but WebKit can miss that while a page loads.
                view.webview().queue_draw();
                Ok(())
            };
            if let Err(error) = cut() {
                tracing::error!("exception.message" = %error, "couldn't make room over the conversation");
            }
        }
    }
}

/// Windows cuts a window to a region, and shows what's behind it through the rest.
#[cfg(windows)]
mod cutter {
    use super::*;
    use windows::Win32::Graphics::Gdi::{
        CombineRgn, CreateRectRgn, DeleteObject, HRGN, RGN_DIFF, SetWindowRgn,
    };
    use wry::WebViewExtWindows as _;

    pub struct Cutter;

    pub fn take_down(drop: impl FnOnce()) {
        drop();
    }

    pub fn build(
        window: &Window,
        builder: WebViewBuilder<'_>,
    ) -> anyhow::Result<(WebView, Cutter)> {
        Ok((builder.build_as_child(window)?, Cutter))
    }

    pub fn zoom(_: f32) -> f64 {
        1.0
    }

    impl Cutter {
        pub fn let_go(&self, view: &WebView) {
            let _ = view.focus_parent();
        }

        pub fn show(&self, view: &WebView, visible: bool, holes: &[(i32, i32, u32, u32)]) {
            // Before it's shown, so a menu that's already open is never covered.
            // SAFETY: these are plain calls about a window that exists as long as `view`.
            // Windows owns the region once it's set, and the others are deleted here.
            unsafe {
                let region = (!holes.is_empty()).then(|| {
                    // Larger than any window, so resizing doesn't have to cut it again.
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

/// On a Mac the web view steps aside while something is over it.
#[cfg(not(any(target_os = "linux", windows)))]
mod cutter {
    use super::*;

    pub struct Cutter;

    pub fn take_down(drop: impl FnOnce()) {
        drop();
    }

    pub fn build(
        window: &Window,
        builder: WebViewBuilder<'_>,
    ) -> anyhow::Result<(WebView, Cutter)> {
        Ok((builder.build_as_child(window)?, Cutter))
    }

    pub fn zoom(_: f32) -> f64 {
        1.0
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

/// WebKit runs on GTK's event loop and GPUI has its own, so GTK gets a turn now and
/// then: often while something is happening, rarely when it isn't.
#[cfg(target_os = "linux")]
pub fn start(cx: &App) -> anyhow::Result<()> {
    use std::time::{Duration, Instant};
    const BUSY: Duration = Duration::from_millis(6);
    const IDLE: Duration = Duration::from_millis(40);
    gtk::init()?;
    cx.spawn(async move |cx| {
        let mut last = Instant::now();
        loop {
            let wait = if last.elapsed() < Duration::from_secs(1) {
                BUSY
            } else {
                IDLE
            };
            cx.background_executor().timer(wait).await;
            // Not forever, or a busy page would hold up the rest of the app.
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
