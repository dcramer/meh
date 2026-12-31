use crate::{
    linux::screen::{Ends, runs_on, screen},
    zoom::Zoom,
};
use gpui_kit::{App, ClipboardEntry, ClipboardItem, Image, ImageFormat};
use gtk::{
    gdk::{SELECTION_CLIPBOARD, SELECTION_PRIMARY},
    gdk_pixbuf::{Colorspace, Pixbuf},
};
use meh_app_web::web::{Parent, build, on_unused_key, start, zoom};
use meh_testing::{TestDir, blocks_until, write_stub_script};
use raw_window_handle::{RawWindowHandle, XcbWindowHandle};
use std::{
    fs::{self, OpenOptions},
    io::{Cursor, Write as _},
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    time::Duration,
};
use wry::{
    Rect, WebView, WebViewBuilder,
    dpi::{PhysicalPosition, PhysicalSize},
};
use x11rb::{
    connection::Connection as _,
    protocol::{
        Event,
        xproto::{AtomEnum, ConnectionExt as _, CreateWindowAux, PropMode, WindowClass},
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

const ITS_NAME: &str = "linux::web_tests::a_page_fits_in_with_gpui_and_the_desktop";
const TELLS: &str = "MEH_TEST_TELLS";
const PAGE: &str = "<script>
    const tell = () => window.ipc.postMessage(`the page is ${innerWidth} wide`);
    addEventListener('resize', tell);
    document.addEventListener('visibilitychange', () => window.ipc.postMessage(`the page is ${document.visibilityState}`));
    addEventListener('pointerdown', () => window.ipc.postMessage('the page was clicked'));
    addEventListener('keydown', (event) => {
        if (event.key !== 'b') return;
        event.preventDefault();
        window.ipc.postMessage('the page took ctrl-b');
    });
    tell();
</script>";

#[test]
fn a_page_fits_in_with_gpui_and_the_desktop() {
    if let Some(tells) = std::env::var_os(TELLS) {
        return on_the_screen(tells.into());
    }
    let folder = TestDir::new();
    let tells = folder.write("told", "");
    let opener = "echo \"opened ${OPEN_RS_TARGET:-$1} on $WAYLAND_DISPLAY, GDK_BACKEND=$GDK_BACKEND\" >> \"$MEH_TEST_TELLS\"";
    for name in ["xdg-open", "powershell.exe"] {
        write_stub_script(&folder.join("bin"), name, opener);
    }
    let (_screen, display) = screen_at_192_dpi();
    let path = std::env::var("PATH").unwrap();
    let bin = folder.join("bin").display().to_string();
    let app = runs_on(&display.1, ITS_NAME)
        .env("PATH", format!("{bin}:{path}"))
        .env("HOME", bin)
        .env("WAYLAND_DISPLAY", "a-wayland-desktop")
        .env("GDK_SCALE", "2")
        .env(TELLS, &tells)
        .spawn();
    let _app = Ends(app.unwrap());
    let all = [
        "copied text",
        "copied text, later",
        "copied a picture",
        "an svg is only an svg",
        "pasted the same jpeg",
        "another app got the jpeg",
        "another app got a png",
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
    does("key ctrl+h");
    hears(&[
        "the app has the keyboard",
        "the page is hidden",
        "the page is visible",
        "the page is 300 wide",
    ]);
}

fn screen_at_192_dpi() -> (Ends, (RustConnection, String)) {
    let (screen, display) = screen();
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
    (screen, (x, display))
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
    copies_an_image(tells, cx);
}

#[expect(clippy::disallowed_methods, reason = "it is what this tests")]
fn copies_an_image(tells: &Path, cx: &App) {
    let svg = Image::from_bytes(ImageFormat::Svg, b"<svg/>".to_vec());
    cx.write_to_clipboard(ClipboardItem::new_image(&svg));
    let offered = gtk::Clipboard::get(&SELECTION_CLIPBOARD).wait_for_targets();
    let offered = offered.unwrap().iter().any(|it| it.name() == "image/png");
    let pasted = cx.read_from_clipboard().unwrap();
    if !offered && pasted == ClipboardItem::new_image(&svg) {
        tell(tells, "an svg is only an svg");
    }
    let mut jpeg = Cursor::new(vec![]);
    let pixels = image::RgbImage::new(2, 2);
    pixels
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .unwrap();
    let jpeg = jpeg.into_inner();
    let copied = Image::from_bytes(ImageFormat::Jpeg, jpeg.clone());
    cx.write_to_clipboard(ClipboardItem::new_image(&copied));
    let pasted = cx.read_from_clipboard();
    if let Some([ClipboardEntry::Image(pasted)]) = pasted.as_ref().map(ClipboardItem::entries)
        && *pasted == copied
    {
        tell(tells, "pasted the same jpeg");
    }
    let tells = tells.to_owned();
    std::thread::spawn(move || {
        if clipboard_in_another_app("image/jpeg") == jpeg {
            tell(&tells, "another app got the jpeg");
        }
        let png = clipboard_in_another_app("image/png");
        if image::guess_format(&png).is_ok_and(|it| it == image::ImageFormat::Png) {
            tell(&tells, "another app got a png");
        }
    });
}

fn clipboard_in_another_app(mime: &str) -> Vec<u8> {
    let (x, at) = x11rb::connect(None).unwrap();
    let (root, window) = (x.setup().roots[at].root, x.generate_id().unwrap());
    let (class, as_usual) = (WindowClass::INPUT_ONLY, CreateWindowAux::new());
    x.create_window(0, window, root, 0, 0, 1, 1, 0, class, 0, &as_usual)
        .unwrap();
    let atom = |name: &str| {
        let asked = x.intern_atom(false, name.as_bytes()).unwrap();
        asked.reply().unwrap().atom
    };
    let (clipboard, target, property) = (atom("CLIPBOARD"), atom(mime), atom("PASTED"));
    x.convert_selection(window, clipboard, target, property, x11rb::CURRENT_TIME)
        .unwrap();
    x.flush().unwrap();
    while !matches!(x.wait_for_event().unwrap(), Event::SelectionNotify(_)) {}
    let given = x.get_property(false, window, property, AtomEnum::ANY, 0, u32::MAX);
    given.unwrap().reply().unwrap().value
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
    let (view, cutter) = &*Box::leak(Box::new(build(&parent, builder, || {}).unwrap()));
    let x = Rc::new(x);
    let asks = x.clone();
    on_unused_key(view, move |it| {
        let held = if it.modifiers.control { "ctrl-" } else { "" };
        tell(&left, &format!("the page left {held}{}", it.key));
        if it.key == "h" {
            cutter.show(view, false, &[]);
            let has = asks.get_input_focus().unwrap().reply().unwrap().focus;
            if has == window {
                tell(&left, "the app has the keyboard");
            }
            gtk::glib::timeout_add_local_once(Duration::from_millis(200), move || {
                fills(view, 600);
                cutter.show(view, true, &[]);
            });
        }
        true
    });
    view.zoom(zoom(2., 1.)).unwrap();
    fills(view, 800);
    cutter.show(view, true, &[]);
    std::mem::forget(x);
}

fn fills(view: &WebView, width: u32) {
    let (position, size) = (PhysicalPosition::new(0, 0), PhysicalSize::new(width, 600));
    view.set_bounds(Rect {
        position: position.into(),
        size: size.into(),
    })
    .unwrap();
}
