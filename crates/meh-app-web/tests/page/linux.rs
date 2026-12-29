use gtk::glib::object::ObjectType as _;
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, WindowHandle, XlibWindowHandle,
};
use std::{
    io::{BufRead as _, BufReader},
    process::{Child, Command, Stdio},
    time::Duration,
};
use wry::{WebView, WebViewExtUnix as _};
use x11rb::{
    COPY_FROM_PARENT,
    connection::Connection as _,
    protocol::xproto::{ConnectionExt as _, CreateWindowAux, WindowClass},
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

pub struct NeverShown {
    _x: RustConnection,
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
    let as_usual = CreateWindowAux::new();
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
    NeverShown { _x: x, window }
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
