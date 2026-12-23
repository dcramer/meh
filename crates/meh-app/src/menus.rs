use crate::{
    About, ActualSize, Back, CloseWindow, Forward, FullScreen, Hide, HideOthers, Jump, Minimize,
    NewThread, NextThread, NextWaiting, OpenSettings, PreviousThread, Quit, ShowAll, ShowKeys,
    ToggleSidebar, ToggleTerminal, ZoomIn, ZoomOut, ZoomWindow,
    shell::{At, come_back},
};
use gpui_kit::{
    component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo},
    *,
};
use meh_client::sidebar::Page;

pub fn start(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &NewThread, cx| come_back(Some(At::New(None)), cx));
    cx.on_action(|_: &OpenSettings, cx| come_back(Some(At::Settings(Page::General)), cx));
    #[cfg(target_os = "macos")]
    cx.on_action(|_: &About, _| show_about());
    cx.set_menus(menus());
}

#[cfg(target_os = "macos")]
fn show_about() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    if let Some(main_thread) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(main_thread);
        unsafe { app.orderFrontStandardAboutPanel(None) };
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
            item(
                "Next thread that needs you, or is unread",
                Box::new(NextWaiting),
            ),
            item("Next thread", Box::new(NextThread)),
            item("Previous thread", Box::new(PreviousThread)),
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
            item("Back", Box::new(Back)),
            item("Forward", Box::new(Forward)),
            MenuItem::Separator,
            item("Full screen", Box::new(FullScreen)),
        ]),
        Menu::new("Window").items([
            item("Minimize", Box::new(Minimize)),
            item("Zoom", Box::new(ZoomWindow)),
        ]),
        Menu::new("Help").items([item("Keyboard shortcuts", Box::new(ShowKeys))]),
    ]
}
