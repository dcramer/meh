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
    cell::Cell,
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

const SHAPE_EXTENT: f64 = 32767.0;

pub struct Cutter {
    x: Rc<RustConnection>,
    parent: u32,
    child: u32,
    last_size: Cell<Option<(i32, i32)>>,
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
    Ok((
        view,
        Cutter {
            x,
            parent,
            child,
            last_size: Cell::new(None),
        },
    ))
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

fn area_to_x11_rect(area: Area) -> Option<Rectangle> {
    let width = (area.right - area.left) as u16;
    let height = (area.bottom - area.top) as u16;
    (width > 0 && height > 0).then_some(Rectangle {
        x: area.left as i16,
        y: area.top as i16,
        width,
        height,
    })
}

fn shape_rects(visible: bool, holes: &[(i32, i32, u32, u32)]) -> Vec<Rectangle> {
    if !visible {
        return Vec::new();
    }
    let whole = Area {
        left: 0.0,
        top: 0.0,
        right: SHAPE_EXTENT,
        bottom: SHAPE_EXTENT,
    };
    let cutouts: Vec<Area> = holes
        .iter()
        .map(|&(x, y, width, height)| {
            let left = i64::from(x);
            let top = i64::from(y);
            Area {
                left: left as f64,
                top: top as f64,
                right: (left + i64::from(width)) as f64,
                bottom: (top + i64::from(height)) as f64,
            }
        })
        .collect();
    around(whole, &cutouts)
        .into_iter()
        .filter_map(area_to_x11_rect)
        .collect()
}

fn should_queue_draw(
    was_visible: bool,
    visible: bool,
    previous_size: Option<(i32, i32)>,
    current_size: Option<(i32, i32)>,
) -> bool {
    visible && (!was_visible || previous_size != current_size)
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
            let _ = self.x.get_input_focus()?.reply()?;
            Ok(())
        };
        if let Err(error) = back() {
            meh_telemetry::report!(
                error,
                "couldn't take the keyboard back from the conversation"
            );
        }
    }

    pub fn show(&self, view: &WebView, visible: bool, holes: &[(i32, i32, u32, u32)]) {
        self.show_with(view, visible, holes, |page| page.queue_draw());
    }

    fn show_with(
        &self,
        view: &WebView,
        visible: bool,
        holes: &[(i32, i32, u32, u32)],
        queue_draw: impl FnOnce(&gtk::Widget),
    ) {
        let page = view.webview();
        let was_visible = page.is_visible();
        if was_visible && !visible {
            self.let_go(view);
            page.hide();
        }
        let rects = shape_rects(visible, holes);
        let cut = || -> anyhow::Result<()> {
            for kind in [SK::BOUNDING, SK::INPUT] {
                self.x.shape_rectangles(
                    SO::SET,
                    kind,
                    ClipOrdering::UNSORTED,
                    self.child,
                    0,
                    0,
                    &rects,
                )?;
            }
            self.x.flush()?;
            Ok(())
        };
        if let Err(error) = cut() {
            meh_telemetry::report!(error, "couldn't make room over the conversation");
        }
        if !was_visible && visible {
            page.show();
            if let Some(window) = page.toplevel() {
                window.size_allocate(&window.allocation());
            }
        }
        let current_size = page.toplevel().map(|window| {
            let allocation = window.allocation();
            (allocation.width(), allocation.height())
        });
        let previous_size = self.last_size.get();
        if visible {
            self.last_size.set(current_size);
        }
        if should_queue_draw(was_visible, visible, previous_size, current_size) {
            queue_draw(page.as_ref());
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn rect_contains(rect: Rectangle, x: i32, y: i32) -> bool {
        let left = i32::from(rect.x);
        let top = i32::from(rect.y);
        let right = left + i32::from(rect.width);
        let bottom = top + i32::from(rect.height);
        (left..right).contains(&x) && (top..bottom).contains(&y)
    }

    fn hole_contains(hole: (i32, i32, u32, u32), x: i32, y: i32) -> bool {
        let left = i64::from(hole.0);
        let top = i64::from(hole.1);
        let right = left + i64::from(hole.2);
        let bottom = top + i64::from(hole.3);
        (left..right).contains(&i64::from(x)) && (top..bottom).contains(&i64::from(y))
    }

    fn rect_tuple(rect: Rectangle) -> (i16, i16, u16, u16) {
        (rect.x, rect.y, rect.width, rect.height)
    }

    #[test]
    fn shape_rects_handles_overlapping_negative_and_extreme_holes() {
        assert!(shape_rects(false, &[(10, 20, 100, 50)]).is_empty());
        assert_eq!(
            shape_rects(true, &[])
                .into_iter()
                .map(rect_tuple)
                .collect::<Vec<_>>(),
            vec![(0, 0, 32767, 32767)]
        );

        let holes = [
            (10, 20, 100, 50),
            (80, 40, 60, 60),
            (-20, 10, 40, 20),
            (0, 0, 0, 50),
            (i32::MAX, i32::MAX, u32::MAX, u32::MAX),
        ];
        let rects = shape_rects(true, &holes);
        for x in [0, 5, 15, 50, 90, 120, 150, 32766] {
            for y in [0, 15, 25, 50, 80, 110, 32766] {
                let covered = rects.iter().filter(|r| rect_contains(**r, x, y)).count();
                let in_hole = holes.iter().any(|h| hole_contains(*h, x, y));
                assert_eq!(
                    covered,
                    usize::from(!in_hole),
                    "point ({x}, {y}) in {rects:?}"
                );
            }
        }
    }

    #[test]
    fn should_queue_draw_handles_hidden_and_missing_toplevel_edges() {
        assert!(!should_queue_draw(false, false, None, Some((800, 600))));
        assert!(should_queue_draw(false, true, None, None));
        assert!(!should_queue_draw(true, true, None, None));
        assert!(should_queue_draw(true, true, None, Some((800, 600))));
    }

    #[test]
    fn cutter_show_applies_atomic_shape_and_only_redraws_on_visibility_or_size_change() {
        use gtk::glib::object::ObjectType as _;
        use std::{
            io::{BufRead as _, BufReader},
            process::{Child, Command, Stdio},
        };
        use x11rb::{
            COPY_FROM_PARENT,
            protocol::{
                Event as XEvent,
                xproto::{CreateWindowAux, WindowClass},
            },
        };

        const TEST_NAME: &str = "web::native::tests::cutter_show_applies_atomic_shape_and_only_redraws_on_visibility_or_size_change";
        const CHILD_ENV: &str = "MEH_TEST_CUTTER_SHOW";

        struct Xvfb(Child);

        impl Drop for Xvfb {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        if std::env::var_os(CHILD_ENV).is_none() {
            let mut screen = Command::new("Xvfb")
                .args(["-displayfd", "1", "-noreset", "-nolisten", "tcp"])
                .args(["-nolisten", "unix"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("this needs Xvfb, which mise setup installs");
            let mut number = String::new();
            BufReader::new(screen.stdout.take().unwrap())
                .read_line(&mut number)
                .unwrap();
            let _screen = Xvfb(screen);
            let display = format!(":{}", number.trim());
            let ended = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST_NAME, "--nocapture"])
                .env("DISPLAY", display)
                .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
                .env_remove("GDK_BACKEND")
                .env(CHILD_ENV, "1")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&ended.stdout);
            let errs = String::from_utf8_lossy(&ended.stderr);
            assert!(
                ended.status.success() && said.contains("1 passed"),
                "stdout:\n{said}\nstderr:\n{errs}"
            );
            return;
        }

        gtk::gdk::set_allowed_backends("x11");
        gtk::init().unwrap();
        let (observer, at) = x11rb::connect(None).unwrap();
        let root = observer.setup().roots[at].root;
        let parent_window = observer.generate_id().unwrap();
        observer
            .create_window(
                COPY_FROM_PARENT as u8,
                parent_window,
                root,
                0,
                0,
                600,
                400,
                0,
                WindowClass::INPUT_OUTPUT,
                COPY_FROM_PARENT,
                &CreateWindowAux::new(),
            )
            .unwrap();
        observer.map_window(parent_window).unwrap().check().unwrap();

        let parent = Parent(XlibWindowHandle::new(parent_window.into()).into());
        let (view, cutter) = build(&parent, WebViewBuilder::new().with_html(""), || {}).unwrap();
        observer
            .shape_select_input(cutter.child, true)
            .unwrap()
            .check()
            .unwrap();
        while observer.poll_for_event().unwrap().is_some() {}

        let draws = Cell::new(0usize);
        let show = |visible: bool, holes: &[(i32, i32, u32, u32)]| -> usize {
            draws.set(0);
            cutter.show_with(&view, visible, holes, |page| {
                draws.set(draws.get() + 1);
                page.queue_draw();
            });
            draws.get()
        };
        let drain_shape_notifies = || -> (usize, usize) {
            cutter.x.get_input_focus().unwrap().reply().unwrap();
            observer.get_input_focus().unwrap().reply().unwrap();
            let (mut bounding, mut input) = (0, 0);
            while let Some(event) = observer.poll_for_event().unwrap() {
                if let XEvent::ShapeNotify(notify) = event
                    && notify.affected_window == cutter.child
                {
                    match notify.shape_kind {
                        SK::BOUNDING => bounding += 1,
                        SK::INPUT => input += 1,
                        _ => {}
                    }
                }
            }
            (bounding, input)
        };
        let assert_x11_shape_excludes = |holes: &[(i32, i32, u32, u32)]| {
            for kind in [SK::BOUNDING, SK::INPUT] {
                let rects = observer
                    .shape_get_rectangles(cutter.child, kind)
                    .unwrap()
                    .reply()
                    .unwrap()
                    .rectangles;
                for x in [0, 15, 30, 60, 110, 150, 200, 399] {
                    for y in [0, 25, 40, 70, 100, 140, 299] {
                        let covered = rects.iter().filter(|r| rect_contains(**r, x, y)).count();
                        let in_hole = holes.iter().any(|h| hole_contains(*h, x, y));
                        assert_eq!(
                            covered,
                            usize::from(!in_hole),
                            "kind {kind:?} point ({x}, {y}) in {rects:?}"
                        );
                    }
                }
            }
        };
        let assert_x11_shape_empty = || {
            for kind in [SK::BOUNDING, SK::INPUT] {
                let rects = observer
                    .shape_get_rectangles(cutter.child, kind)
                    .unwrap()
                    .reply()
                    .unwrap()
                    .rectangles;
                assert!(rects.is_empty(), "kind {kind:?} had {rects:?}");
            }
        };

        assert_eq!(show(false, &[]), 0);
        let _ = drain_shape_notifies();
        assert_x11_shape_empty();

        view.set_bounds(Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: PhysicalSize::new(400, 300).into(),
        })
        .unwrap();
        let first_hole = [(20, 30, 100, 60)];
        assert_eq!(show(true, &first_hole), 1);
        assert_eq!(drain_shape_notifies(), (1, 1));
        assert_x11_shape_excludes(&first_hole);

        let second_hole = [(40, 50, 120, 80)];
        assert_eq!(show(true, &second_hole), 0);
        assert_eq!(drain_shape_notifies(), (1, 1));
        assert_x11_shape_excludes(&second_hole);

        view.set_bounds(Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: PhysicalSize::new(500, 300).into(),
        })
        .unwrap();
        assert_eq!(show(true, &second_hole), 1);
        let _ = drain_shape_notifies();
        assert_x11_shape_excludes(&second_hole);

        assert_eq!(show(true, &[(-10, -10, 40000, 40000)]), 0);
        let _ = drain_shape_notifies();
        assert_x11_shape_empty();

        assert_eq!(show(false, &[]), 0);
        let _ = drain_shape_notifies();
        assert_x11_shape_empty();

        assert_eq!(show(true, &[]), 1);
        let _ = drain_shape_notifies();
        assert_x11_shape_excludes(&[]);

        unsafe {
            webkit2gtk_sys::webkit_web_view_terminate_web_process(view.webview().as_ptr().cast())
        };
        take_down(|| drop(view));
    }
}
