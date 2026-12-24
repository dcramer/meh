use super::{super::Parent, build, on_unused_key, start, zoom};
use crate::zoom::Zoom;
use gpui_kit::{App, ClipboardEntry};
use gtk::{
    gdk::{SELECTION_CLIPBOARD, SELECTION_PRIMARY},
    gdk_pixbuf::{Colorspace, Pixbuf},
};
use meh_testing::{Folder, blocks_until};
use raw_window_handle::{RawWindowHandle, XcbWindowHandle};
use std::{
    fs::{self, OpenOptions},
    io::{BufRead as _, BufReader, Write as _},
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
use wry::{
    Rect, WebViewBuilder,
    dpi::{PhysicalPosition, PhysicalSize},
};
use x11rb::{
    connection::Connection as _,
    protocol::xproto::{AtomEnum, ConnectionExt as _, CreateWindowAux, PropMode, WindowClass},
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

const ITS_NAME: &str = "web::native::tests::a_page_fits_in_with_gpui_and_the_desktop";
const TELLS: &str = "MEH_TEST_TELLS";
const PAGE: &str = "<script>
    const tell = () => window.ipc.postMessage(`the page is ${innerWidth} wide`);
    addEventListener('resize', tell);
    addEventListener('pointerdown', () => window.ipc.postMessage('the page was clicked'));
    addEventListener('keydown', (event) => {
        if (event.key !== 'b') return;
        event.preventDefault();
        window.ipc.postMessage('the page took ctrl-b');
    });
    tell();
</script>";

struct Ends(Child);

impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_page_fits_in_with_gpui_and_the_desktop() {
    if let Some(tells) = std::env::var_os(TELLS) {
        return on_the_screen(tells.into());
    }
    let folder = Folder::new();
    let tells = folder.write("told", "");
    let opener = "#!/bin/sh\necho \"opened ${OPEN_RS_TARGET:-$1} on $WAYLAND_DISPLAY, GDK_BACKEND=$GDK_BACKEND\" >> \"$MEH_TEST_TELLS\"\n";
    for name in ["xdg-open", "powershell.exe"] {
        let opener = folder.write(Path::new("bin").join(name), opener);
        fs::set_permissions(&opener, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let (_screen, display) = screen_at_192_dpi();
    let path = std::env::var("PATH").unwrap();
    let bin = folder.join("bin").display().to_string();
    let app = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", ITS_NAME, "--nocapture"])
        .env("PATH", format!("{bin}:{path}"))
        .env("HOME", bin)
        .env("DISPLAY", &display.1)
        .env("WAYLAND_DISPLAY", "a-wayland-desktop")
        .env("GDK_SCALE", "2")
        .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
        .env(TELLS, &tells)
        .env_remove("GDK_BACKEND")
        .spawn();
    let _app = Ends(app.unwrap());
    let all = [
        "copied text",
        "copied text, later",
        "copied a picture",
        "selected text",
        "the page is 400 wide",
        "opened https://meh.tools/ on a-wayland-desktop, GDK_BACKEND=",
    ];
    let told = || fs::read_to_string(&tells).unwrap();
    let hears = |all: &[&str]| {
        blocks_until(told, |told| {
            all.iter().all(|one| told.lines().any(|line| line == *one))
        });
    };
    let does = |what: &str| {
        let mut tool = Command::new("xdotool");
        let done = tool.args(what.split(' ')).env("DISPLAY", &display.1);
        let done = done.status();
        assert!(done.expect("mise setup installs xdotool").success());
    };
    hears(&all);
    does("mousemove 400 300 click 1");
    hears(&["the page was clicked"]);
    does("key ctrl+b ctrl+k F11");
    hears(&[
        "the page took ctrl-b",
        "the page left ctrl-k",
        "the page left f11",
    ]);
    assert!(!told().contains("the page left ctrl-b"));
}

fn screen_at_192_dpi() -> (Ends, (RustConnection, String)) {
    let mut screen = Command::new("Xvfb")
        .args([
            "-displayfd",
            "1",
            "-noreset",
            "-nolisten",
            "tcp",
            "-nolisten",
            "unix",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("this needs Xvfb, which mise setup installs");
    let mut number = String::new();
    let out = screen.stdout.take().unwrap();
    BufReader::new(out).read_line(&mut number).unwrap();
    let display = format!(":{}", number.trim());
    let (x, at) = x11rb::connect(Some(&display)).unwrap();
    let (root, resources) = (x.setup().roots[at].root, AtomEnum::RESOURCE_MANAGER);
    x.change_property8(
        PropMode::REPLACE,
        root,
        resources,
        AtomEnum::STRING,
        b"Xft.dpi:\t192\n",
    )
    .unwrap()
    .check()
    .unwrap();
    (Ends(screen), (x, display))
}

fn on_the_screen(tells: PathBuf) {
    Zoom::default().application().run(move |cx| {
        start(cx).unwrap();
        copies(&tells, cx);
        shows_a_page(&tells);
        cx.open_url("https://meh.tools/");
    });
}

fn tell(to: &Path, what: &str) {
    let mut to = OpenOptions::new().append(true).open(to).unwrap();
    writeln!(to, "{what}").unwrap();
}

fn copies(tells: &Path, cx: &App) {
    let clipboard = gtk::Clipboard::get(&SELECTION_CLIPBOARD);
    clipboard.set_text("text");
    let text = cx.read_from_clipboard().and_then(|it| it.text());
    tell(tells, &format!("copied {}", text.unwrap_or_default()));
    let (later, reads) = (tells.to_owned(), cx.read_from_clipboard_async());
    cx.spawn(async move |_| {
        let text = reads.await.unwrap().and_then(|it| it.text());
        tell(
            &later,
            &format!("copied {}, later", text.unwrap_or_default()),
        );
    })
    .detach();
    clipboard.set_image(&Pixbuf::new(Colorspace::Rgb, false, 8, 2, 2).unwrap());
    let picture = cx.read_from_clipboard().unwrap();
    if let [ClipboardEntry::Image(_)] = picture.entries() {
        tell(tells, "copied a picture");
    }
    gtk::Clipboard::get(&SELECTION_PRIMARY).set_text("text");
    let text = cx.read_from_primary().and_then(|it| it.text());
    tell(tells, &format!("selected {}", text.unwrap_or_default()));
}

fn shows_a_page(tells: &Path) {
    let (x, at) = x11rb::connect(None).unwrap();
    let screen = &x.setup().roots[at];
    let window = x.generate_id().unwrap();
    let (depth, border) = (screen.root_depth, 0);
    let (class, visual, as_usual) = (
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        CreateWindowAux::new(),
    );
    x.create_window(
        depth,
        window,
        screen.root,
        0,
        0,
        800,
        600,
        border,
        class,
        visual,
        &as_usual,
    )
    .unwrap();
    x.map_window(window).unwrap().check().unwrap();
    let parent = Parent(RawWindowHandle::Xcb(XcbWindowHandle::new(
        window.try_into().unwrap(),
    )));
    let (tells, left) = (tells.to_owned(), tells.to_owned());
    let builder = WebViewBuilder::new()
        .with_html(PAGE)
        .with_ipc_handler(move |said| tell(&tells, said.body()));
    let (view, cutter) = build(&parent, builder).unwrap();
    on_unused_key(&view, move |it| {
        let held = if it.modifiers.control { "ctrl-" } else { "" };
        tell(&left, &format!("the page left {held}{}", it.key));
        true
    });
    view.zoom(zoom(2., 1.)).unwrap();
    let (position, size) = (PhysicalPosition::new(0, 0), PhysicalSize::new(800, 600));
    view.set_bounds(Rect {
        position: position.into(),
        size: size.into(),
    })
    .unwrap();
    cutter.show(&view, true, &[]);
    std::mem::forget((x, view, cutter));
}
