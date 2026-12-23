use crate::{
    About, ActualSize, CloseAll, CloseWindow, FindFile, Hide, HideOthers, Jump, Minimize,
    MinimizeAll, NewThread, NextThread, NextWaiting, OpenNth, OpenSettings, PreviousThread, Quit,
    ShowAll, ShowKeys, ThreadAbove, ThreadBelow, ToggleSidebar, ToggleTerminal, ZoomIn, ZoomOut,
    ZoomWindow,
    shell::{At, come_back},
};
#[cfg(target_os = "macos")]
use crate::{Dictate, ShowEmoji};
use gpui_kit::{
    component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo},
    *,
};
use meh_client::sidebar::Page;
#[cfg(target_os = "macos")]
use objc2::{runtime::Sel, sel};

const NTH: [&str; 9] = [
    "First thread",
    "Second thread",
    "Third thread",
    "Fourth thread",
    "Fifth thread",
    "Sixth thread",
    "Seventh thread",
    "Eighth thread",
    "Ninth thread",
];

pub fn start(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &NewThread, cx| come_back(Some(At::New(None)), cx));
    cx.on_action(|_: &OpenSettings, cx| come_back(Some(At::Settings(Page::General)), cx));
    cx.on_action(|_: &MinimizeAll, cx| in_every_window(cx, |window| window.minimize_window()));
    cx.on_action(|_: &CloseAll, cx| in_every_window(cx, Window::remove_window));
    #[cfg(target_os = "macos")]
    {
        cx.on_action(|_: &About, _| show_about());
        cx.on_action(|_: &Dictate, cx| ask_the_system(sel!(startDictation:), cx));
        cx.on_action(|_: &ShowEmoji, cx| ask_the_system(sel!(orderFrontCharacterPalette:), cx));
    }
    cx.set_menus(menus());
}

fn in_every_window(cx: &mut App, does: impl Fn(&mut Window) + 'static) {
    cx.defer(move |cx| {
        for window in cx.windows() {
            let _ = window.update(cx, |_, window, _| does(window));
        }
    });
}

#[cfg(target_os = "macos")]
fn ask_the_system(does: Sel, cx: &mut App) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    cx.spawn(async move |_| {
        if let Some(main_thread) = MainThreadMarker::new() {
            let app = NSApplication::sharedApplication(main_thread);
            unsafe { app.sendAction_to_from(does, None, None) };
        }
    })
    .detach();
}

#[cfg(target_os = "macos")]
fn show_about() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    if let Some(main_thread) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(main_thread);
        app.orderFrontStandardAboutPanel(None);
    }
}

fn menus() -> Vec<Menu> {
    let item = |name: &'static str, action: Box<dyn Action>| MenuItem::Action {
        name: name.into(),
        action,
        os_action: None,
        checked: false,
        disabled: false,
    };
    let edit = |name: &'static str, action: Box<dyn Action>, os| MenuItem::Action {
        name: name.into(),
        action,
        os_action: Some(os),
        checked: false,
        disabled: false,
    };
    let nth = NTH.into_iter().zip(1..);
    let nth = nth.map(|(name, nth)| item(name, Box::new(OpenNth(nth))));
    vec![
        Menu::new("meh").items([
            item("About meh", Box::new(About)),
            MenuItem::Separator,
            item("Settings…", Box::new(OpenSettings)),
            MenuItem::Separator,
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::Separator,
            item("Hide meh", Box::new(Hide)),
            item("Hide others", Box::new(HideOthers)),
            item("Show all", Box::new(ShowAll)),
            MenuItem::Separator,
            item("Quit meh", Box::new(Quit)),
        ]),
        Menu::new("Thread").items([
            item("New thread", Box::new(NewThread)),
            item("Jump to anything", Box::new(Jump)),
            item("Find a file", Box::new(FindFile)),
            item(
                "Next thread that needs you, or is unread",
                Box::new(NextWaiting),
            ),
            item("Next thread", Box::new(NextThread)),
            item("Previous thread", Box::new(PreviousThread)),
            item("Thread above", Box::new(ThreadAbove)),
            item("Thread below", Box::new(ThreadBelow)),
            MenuItem::submenu(Menu::new("Open").items(nth)),
            MenuItem::Separator,
            item("Close window", Box::new(CloseWindow)),
        ]),
        Menu::new("Edit").items([
            edit("Undo", Box::new(Undo), OsAction::Undo),
            edit("Redo", Box::new(Redo), OsAction::Redo),
            MenuItem::Separator,
            edit("Cut", Box::new(Cut), OsAction::Cut),
            edit("Copy", Box::new(Copy), OsAction::Copy),
            edit("Paste", Box::new(Paste), OsAction::Paste),
            edit("Select all", Box::new(SelectAll), OsAction::SelectAll),
        ]),
        Menu::new("View").items([
            item("Show or hide the sidebar", Box::new(ToggleSidebar)),
            item("Show or hide the terminal", Box::new(ToggleTerminal)),
            MenuItem::Separator,
            item("Zoom in", Box::new(ZoomIn)),
            item("Zoom out", Box::new(ZoomOut)),
            item("Actual size", Box::new(ActualSize)),
            MenuItem::Separator,
        ]),
        Menu::new("Window").items([
            item("Minimize", Box::new(Minimize)),
            item("Zoom", Box::new(ZoomWindow)),
        ]),
        Menu::new("Help").items([item("Keyboard shortcuts", Box::new(ShowKeys))]),
    ]
}
