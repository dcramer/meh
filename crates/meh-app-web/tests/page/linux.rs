use super::waits_for;
use gtk::glib::object::ObjectType as _;
use meh_app_web::web::{Parent, build};
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, WindowHandle, XlibWindowHandle,
};
use std::{
    io::{BufRead as _, BufReader},
    process::{Child, Command, Stdio},
    time::Duration,
};
use wry::{
    Rect, WebView, WebViewBuilder, WebViewExtUnix as _,
    dpi::{PhysicalPosition, PhysicalSize},
};
use x11rb::{
    COPY_FROM_PARENT,
    connection::Connection as _,
    protocol::{
        Event,
        shape::{ConnectionExt as _, SK},
        xproto::{ConnectionExt as _, CreateWindowAux, ImageFormat, WindowClass},
    },
    rust_connection::RustConnection,
};

pub struct Screen(Child);

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn screen() -> (Screen, String) {
    let mut screen = Command::new("Xvfb")
        .args(["-displayfd", "1", "-nolisten", "tcp", "-nolisten", "unix"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("this needs Xvfb, which mise setup installs");
    let mut number = String::new();
    let out = screen.stdout.take().unwrap();
    BufReader::new(out).read_line(&mut number).unwrap();
    (Screen(screen), format!(":{}", number.trim()))
}

const BLACK: u32 = 0;

pub struct NeverShown {
    x: RustConnection,
    window: u32,
}

impl HasWindowHandle for NeverShown {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = RawWindowHandle::Xlib(XlibWindowHandle::new(self.window.into()));
        Ok(unsafe { WindowHandle::borrow_raw(handle) })
    }
}

pub fn never_shown() -> NeverShown {
    gtk::gdk::set_allowed_backends("x11");
    gtk::init().unwrap();
    let (x, at) = x11rb::connect(None).unwrap();
    let root = x.setup().roots[at].root;
    let window = x.generate_id().unwrap();
    let (depth, class) = (COPY_FROM_PARENT as u8, WindowClass::INPUT_OUTPUT);
    let as_usual = CreateWindowAux::new().background_pixel(BLACK);
    x.create_window(
        depth,
        window,
        root,
        0,
        0,
        400,
        300,
        0,
        class,
        COPY_FROM_PARENT,
        &as_usual,
    )
    .unwrap();
    x.map_window(window).unwrap().check().unwrap();
    NeverShown { x, window }
}

impl NeverShown {
    fn shows(&self, what: &str, (x, y): (i16, i16), colour: u32) {
        waits_for(what, || {
            let format = ImageFormat::Z_PIXMAP;
            let asked = self.x.get_image(format, self.window, x, y, 1, 1, !0);
            let data = asked.unwrap().reply().unwrap().data;
            let seen = u32::from_le_bytes(data.try_into().unwrap()) & 0xff_ffff;
            (seen == colour).then_some(())
        });
    }

    fn times_reshaped(&self) -> Vec<SK> {
        self.x.get_input_focus().unwrap().reply().unwrap();
        let events = std::iter::from_fn(|| self.x.poll_for_event().unwrap());
        let kinds = events.filter_map(|event| match event {
            Event::ShapeNotify(its) => Some(its.shape_kind),
            _ => None,
        });
        kinds.collect()
    }
}

pub fn a_menu_cuts_its_hole_in_one_step_and_leaves_the_page_whole() {
    const RED: u32 = 0xff_0000;
    const MENU: (i32, i32, u32, u32) = (40, 50, 120, 80);
    const IN_MENU: (i16, i16) = (100, 90);
    let parent = never_shown();
    let handle = parent.window_handle().unwrap().as_raw();
    let page = WebViewBuilder::new().with_html("<body style='background: #f00'>");
    let (view, cutter) = build(&Parent(handle), page, || {}).unwrap();
    let bounds = Rect {
        position: PhysicalPosition::new(0, 0).into(),
        size: PhysicalSize::new(400, 300).into(),
    };
    view.set_bounds(bounds).unwrap();
    cutter.show(&view, true, &[]);
    parent.shows("the page", IN_MENU, RED);

    let inside = parent.x.query_tree(parent.window).unwrap().reply().unwrap();
    let hears = parent.x.shape_select_input(inside.children[0], true);
    hears.unwrap().check().unwrap();
    parent.times_reshaped();
    for holes in [&[MENU][..], &[]] {
        cutter.show(&view, true, holes);
        assert_eq!(parent.times_reshaped(), [SK::BOUNDING, SK::INPUT]);
        let (what, colour) = match holes {
            [] => ("the page where a menu was", RED),
            _ => ("the hole for a menu", BLACK),
        };
        parent.shows(what, IN_MENU, colour);
    }
    close(view);
}

pub fn turns() {
    gtk::glib::timeout_add_local_once(Duration::from_millis(20), || {});
    gtk::main_iteration_do(true);
}

#[link(name = "webkit2gtk-4.1")]
unsafe extern "C" {
    fn webkit_web_view_terminate_web_process(view: *mut std::ffi::c_void);
}

pub fn crashes_now(view: &WebView) {
    unsafe { webkit_web_view_terminate_web_process(view.webview().as_ptr().cast()) };
}

pub fn close(view: WebView) {
    crashes_now(&view);
    drop(view);
    for _ in 0..50 {
        if !gtk::events_pending() {
            break;
        }
        gtk::main_iteration_do(false);
    }
    gtk::gdk::Display::default().inspect(gtk::gdk::Display::sync);
}
