use crate::{
    About, ActualSize, CloseAll, CloseTabOrWindow, ExpandPane, FindFile, FindInThread, Hide,
    HideOthers, Jump, Minimize, MinimizeAll, NewThread, NextTab, NextThread, NextWaiting, OpenNth,
    OpenSettings, PreviousTab, PreviousThread, Quit, ShowAll, ShowKeys, ThreadAbove, ThreadBelow,
    ToggleConversationView, ToggleSidePanel, ToggleSidebar, ToggleTerminal, ZoomIn, ZoomOut,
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
    cx.on_action(|_: &MinimizeAll, cx| {
        cx.defer(|cx| {
            for window in cx.windows() {
                let _ = window.update(cx, |_, window, cx| {
                    window.dispatch_action(Box::new(Minimize), cx);
                });
            }
        });
    });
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
    let nth = NTH.into_iter().zip(1..);
    let nth = nth.map(|(name, nth)| MenuItem::action(name, OpenNth(nth)));
    vec![
        Menu::new("meh").items([
            MenuItem::action("About meh", About),
            MenuItem::Separator,
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::Separator,
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::Separator,
            MenuItem::action("Hide meh", Hide),
            MenuItem::action("Hide others", HideOthers),
            MenuItem::action("Show all", ShowAll),
            MenuItem::Separator,
            MenuItem::action("Quit meh", Quit),
        ]),
        Menu::new("Thread").items([
            MenuItem::action("New thread", NewThread),
            MenuItem::action("Jump to anything", Jump),
            MenuItem::action("Find in this thread", FindInThread),
            MenuItem::action("Find a file", FindFile),
            MenuItem::action("Next thread that needs you, or is unread", NextWaiting),
            MenuItem::action("Next thread", NextThread),
            MenuItem::action("Previous thread", PreviousThread),
            MenuItem::action("Thread above", ThreadAbove),
            MenuItem::action("Thread below", ThreadBelow),
            MenuItem::action("Previous tab", PreviousTab),
            MenuItem::action("Next tab", NextTab),
            MenuItem::action("Expand or collapse the right pane", ExpandPane),
            MenuItem::submenu(Menu::new("Open").items(nth)),
            MenuItem::Separator,
            MenuItem::action("Close tab or window", CloseTabOrWindow),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::Separator,
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select all", SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("View").items([
            MenuItem::action("Show or hide the sidebar", ToggleSidebar),
            MenuItem::action("Show or hide the right pane", ToggleSidePanel),
            MenuItem::action("Show or hide the terminal", ToggleTerminal),
            MenuItem::action(
                "Switch between summary and transcript",
                ToggleConversationView,
            ),
            MenuItem::Separator,
            MenuItem::action("Zoom in", ZoomIn),
            MenuItem::action("Zoom out", ZoomOut),
            MenuItem::action("Actual size", ActualSize),
            MenuItem::Separator,
        ]),
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", ZoomWindow),
        ]),
        Menu::new("Help").items([MenuItem::action("Keyboard shortcuts", ShowKeys)]),
    ]
}
