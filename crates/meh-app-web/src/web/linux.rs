use super::{
    clip_rects::{Area, around},
    *,
};
use gtk::{
    gdk::{Atom, Event, EventKey, ModifierType, SELECTION_CLIPBOARD, SELECTION_PRIMARY},
    glib::object::{CastNone as _, IsA, ObjectExt as _},
    prelude::{GtkSettingsExt as _, ToValue as _, WidgetExt as _},
    {TargetEntry, TargetFlags},
};
use raw_window_handle::XlibWindowHandle;
use std::{
    rc::Rc,
    time::{Duration, Instant},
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

const WHOLE_PAGE: Area = Area {
    left: 0.,
    top: 0.,
    right: i16::MAX as f64,
    bottom: i16::MAX as f64,
};

pub struct Cutter {
    x: Rc<RustConnection>,
    parent: u32,
    child: u32,
}

pub fn build(
    parent: &Parent,
    builder: WebViewBuilder<'_>,
    crashed: impl Fn() + 'static,
) -> anyhow::Result<(WebView, Cutter)> {
    let parent = match parent.0 {
        RawWindowHandle::Xcb(handle) => handle.window.get(),
        RawWindowHandle::Xlib(handle) => u32::try_from(handle.window)?,
        _ => anyhow::bail!("meh needs X11, or XWayland, to show conversations"),
    };
    let (x, _) = x11rb::connect(None)?;
    let children = |x: &RustConnection| anyhow::Ok(x.query_tree(parent)?.reply()?.children);
    let before = children(&x)?;
    let within = Parent(XlibWindowHandle::new(parent.into()).into());
    let view = crashes::build(&within, builder, crashed)?;
    gtk::gdk::Display::default().inspect(gtk::gdk::Display::sync);
    let child = children(&x)?.into_iter().find(|id| !before.contains(id));
    let child = child.ok_or_else(|| anyhow::anyhow!("the web view has no window"))?;
    listen(&view.webview(), false);
    let x = Rc::new(x);
    let its = x.clone();
    view.webview().connect_button_press_event(move |view, _| {
        takes_keyboard(&its, child, view);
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

fn takes_keyboard(x: &RustConnection, child: u32, view: &impl IsA<gtk::Widget>) {
    listen(view, true);
    let take = || -> anyhow::Result<()> {
        let inside = x.query_tree(child)?.reply()?.children;
        let page = inside.first().copied().unwrap_or(child);
        x.set_input_focus(InputFocus::PARENT, page, x11rb::CURRENT_TIME)?;
        Ok(x.flush()?)
    };
    if let Err(error) = take() {
        meh_telemetry::report!(error, "couldn't give the page the keyboard");
    }
}

fn listen(view: &impl IsA<gtk::Widget>, wanted: bool) {
    let keys = gtk::gdk::EventMask::KEY_PRESS_MASK | gtk::gdk::EventMask::KEY_RELEASE_MASK;
    if let Some(window) = view.window() {
        let mut events = window.events();
        events.set(keys, wanted);
        window.set_events(events);
    }
}

pub fn on_unused_key(view: &WebView, takes: impl Fn(&Keystroke) -> bool + 'static) {
    let Some(window) = view.webview().toplevel() else {
        return;
    };
    window.connect_local("key-press-event", true, move |with| {
        let event = with.get(1).and_then(|it| it.get::<Event>().ok());
        let pressed = event.and_then(|it| it.downcast::<EventKey>().ok());
        let pressed = pressed.and_then(|it| keystroke(&it));
        Some(pressed.is_some_and(|it| takes(&it)).to_value())
    });
}

fn keystroke(event: &EventKey) -> Option<Keystroke> {
    let held = |key| event.state().contains(key);
    let typed = event.keyval();
    let key = match typed.name()?.as_str() {
        "Tab" | "ISO_Left_Tab" => "tab".to_owned(),
        "F11" => "f11".to_owned(),
        _ => typed.to_unicode()?.to_lowercase().to_string(),
    };
    Some(Keystroke {
        modifiers: Modifiers {
            control: held(ModifierType::CONTROL_MASK),
            alt: held(ModifierType::MOD1_MASK),
            shift: held(ModifierType::SHIFT_MASK),
            platform: held(ModifierType::SUPER_MASK),
            function: false,
        },
        key,
        key_char: None,
    })
}

impl Cutter {
    pub fn focus(&self, view: &WebView) {
        let _ = view.focus();
        takes_keyboard(&self.x, self.child, &view.webview());
    }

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
        let page = view.webview();
        match (page.is_visible(), visible) {
            (true, false) => {
                self.let_go(view);
                page.hide();
            }
            (false, true) => {
                page.show();
                if let Some(window) = page.toplevel() {
                    window.size_allocate(&window.allocation());
                }
            }
            _ => {}
        }
        let holes: Vec<_> = holes
            .iter()
            .map(|&(x, y, width, height)| {
                let (left, top) = (f64::from(x), f64::from(y));
                Area {
                    left,
                    top,
                    right: left + f64::from(width),
                    bottom: top + f64::from(height),
                }
            })
            .collect();
        let shown = visible.then(|| around(WHOLE_PAGE, &holes));
        let shown: Vec<_> = shown
            .into_iter()
            .flatten()
            .map(|area| Rectangle {
                x: area.left as i16,
                y: area.top as i16,
                width: (area.right - area.left) as u16,
                height: (area.bottom - area.top) as u16,
            })
            .collect();
        let cut = || -> anyhow::Result<()> {
            for kind in [SK::BOUNDING, SK::INPUT] {
                let (order, child) = (ClipOrdering::UNSORTED, self.child);
                self.x
                    .shape_rectangles(SO::SET, kind, order, child, 0, 0, &shown)?;
            }
            self.x.get_input_focus()?.reply()?;
            page.queue_draw();
            Ok(())
        };
        if let Err(error) = cut() {
            meh_telemetry::report!(error, "couldn't make room over the conversation");
        }
    }
}

pub fn start(cx: &App) -> anyhow::Result<()> {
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

pub fn copied_in_a_page() -> Option<Option<ClipboardItem>> {
    what_gtk_has(&SELECTION_CLIPBOARD)
}

pub fn selected_in_a_page() -> Option<Option<ClipboardItem>> {
    what_gtk_has(&SELECTION_PRIMARY)
}

pub fn pastes_with_middle_click() -> bool {
    let settings = gtk::is_initialized_main_thread().then(gtk::Settings::default);
    let settings = settings.flatten();
    settings.is_none_or(|settings| settings.is_gtk_enable_primary_paste())
}

fn what_gtk_has(selection: &Atom) -> Option<Option<ClipboardItem>> {
    let is_ours =
        gtk::is_initialized_main_thread() && gtk::gdk::selection_owner_get(selection).is_some();
    is_ours.then(|| read_what_gtk_has(selection))
}

fn read_what_gtk_has(selection: &Atom) -> Option<ClipboardItem> {
    let copied = gtk::Clipboard::get(selection);
    let offered = copied.wait_for_targets().unwrap_or_default();
    let image = offered.iter().find_map(|target| {
        let format = ImageFormat::from_mime_type(&target.name())?;
        let bytes = copied.wait_for_contents(target)?.data();
        (!bytes.is_empty()).then(|| Image::from_bytes(format, bytes))
    });
    match image {
        Some(image) => Some(ClipboardItem::new_image(&image)),
        None => Some(ClipboardItem::new_string(copied.wait_for_text()?.into())),
    }
}

pub fn copy_image(image: &Image) -> anyhow::Result<()> {
    let own = image.format.mime_type();
    let png = ImageFormat::Png.mime_type();
    let mut targets = vec![TargetEntry::new(own, TargetFlags::empty(), 0)];
    if !matches!(image.format, ImageFormat::Png | ImageFormat::Svg) {
        targets.push(TargetEntry::new(png, TargetFlags::empty(), 0));
    }
    let image = image.clone();
    let is_copied = gtk::Clipboard::get(&SELECTION_CLIPBOARD).set_with_data(&targets, {
        move |_, asked, _| {
            let target = asked.target();
            if target.name() == own {
                return asked.set(&target, 8, &image.bytes);
            }
            match image_formats::decode(&image).and_then(|it| image_formats::png(&it)) {
                Ok(png) => asked.set(&target, 8, &png),
                Err(error) => tracing::warn!("couldn't offer a copied image as a PNG: {error}"),
            }
        }
    });
    anyhow::ensure!(is_copied, "GTK couldn't take the clipboard");
    Ok(())
}

pub fn snapshot_png(
    view: &WebView,
    done: futures_channel::oneshot::Sender<Result<Vec<u8>, String>>,
) {
    use gtk::glib::object::ObjectType as _;
    use std::ffi::{c_int, c_uint, c_void};

    type CairoWriteFunc =
        unsafe extern "C" fn(closure: *mut c_void, data: *const u8, length: c_uint) -> c_int;

    unsafe extern "C" {
        fn cairo_surface_write_to_png_stream(
            surface: *mut c_void,
            write_func: CairoWriteFunc,
            closure: *mut c_void,
        ) -> c_int;
        fn cairo_surface_destroy(surface: *mut c_void);
    }

    unsafe extern "C" fn write_png_chunk(
        closure: *mut c_void,
        data: *const u8,
        length: c_uint,
    ) -> c_int {
        let buf = unsafe { &mut *closure.cast::<Vec<u8>>() };
        let slice = unsafe { std::slice::from_raw_parts(data, length as usize) };
        buf.extend_from_slice(slice);
        0
    }

    unsafe extern "C" fn on_snapshot(
        source: *mut gtk::glib::gobject_ffi::GObject,
        result: *mut gtk::gio::ffi::GAsyncResult,
        user_data: *mut c_void,
    ) {
        let tx = unsafe {
            Box::from_raw(
                user_data.cast::<futures_channel::oneshot::Sender<Result<Vec<u8>, String>>>(),
            )
        };
        let mut err: *mut gtk::glib::ffi::GError = std::ptr::null_mut();
        let raw = unsafe {
            webkit2gtk_sys::webkit_web_view_get_snapshot_finish(
                source.cast(),
                result.cast(),
                &mut err,
            )
        };
        if raw.is_null() {
            let msg = if !err.is_null() {
                let text = unsafe {
                    std::ffi::CStr::from_ptr((*err).message)
                        .to_string_lossy()
                        .into_owned()
                };
                unsafe { gtk::glib::ffi::g_error_free(err) };
                text
            } else {
                "snapshot returned null surface".to_owned()
            };
            let _ = tx.send(Err(msg));
            return;
        }
        let mut buf = Vec::new();
        let status = unsafe {
            cairo_surface_write_to_png_stream(
                raw.cast(),
                write_png_chunk,
                (&raw mut buf).cast::<c_void>(),
            )
        };
        unsafe { cairo_surface_destroy(raw.cast()) };
        let encoded = if status == 0 {
            Ok(buf)
        } else {
            Err(format!("cairo PNG write failed with status {status}"))
        };
        let _ = tx.send(encoded);
    }

    let raw_view: *mut webkit2gtk_sys::WebKitWebView = view.webview().as_ptr().cast();
    let user_data = Box::into_raw(Box::new(done)).cast::<c_void>();
    unsafe {
        webkit2gtk_sys::webkit_web_view_get_snapshot(
            raw_view,
            webkit2gtk_sys::WEBKIT_SNAPSHOT_REGION_VISIBLE,
            webkit2gtk_sys::WEBKIT_SNAPSHOT_OPTIONS_NONE,
            std::ptr::null_mut(),
            Some(on_snapshot),
            user_data,
        );
    }
}
