#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod activity;
mod app_state;
mod artifact_view;
mod automations;
mod beside;
mod block_viewer;
mod cards;
mod chart_marks;
mod chips;
mod code_boxes;
mod composer;
#[cfg(all(debug_assertions, target_os = "macos"))]
mod dock;
mod draft_field;
mod drawing;
mod escape_key;
mod file_download;
#[cfg(debug_assertions)]
mod gallery;
mod groups;
mod html_page;
mod icon_picker;
mod icon_tiles;
mod icons;
mod keys;
mod landscape;
#[cfg(target_os = "linux")]
mod linux;
mod logos;
mod mascot;
mod mascot_renderer;
mod mascot_shading;
mod menus;
mod middle_click;
mod motion;
mod notifications;
mod overlays;
mod page;
mod page_keys;
mod pairing_approval;
mod pane_resize;
mod panel;
mod picker;
mod pickers;
mod question;
mod quick_open;
mod row_transitions;
mod screen;
mod settings;
mod setup;
mod shell;
mod sidebar;
mod skill_dialog;
mod spaces;
mod speech;
mod startup_trace;
mod switch_list;
mod tab_drag;
mod terminal;
mod theme;
mod thread_menu;
mod tips;
mod titlebar;
mod toasts;
#[cfg(not(target_os = "macos"))]
mod tray;
mod ui;
mod ui_inspector;
mod unsent;
mod update_ring;
mod updates;
mod zoom;

use gpui_kit::*;
use meh_client::{sidebar::Page, theme::Theme};
use meh_client_mock::{Pacing, Scenario};
use meh_desktop::{prefs::Folder, single_instance::Openings};

actions!(
    meh,
    [
        NewThread,
        Jump,
        FindFile,
        FindInThread,
        OpenSettings,
        ToggleSidebar,
        ToggleSidePanel,
        ToggleConversationView,
        ExpandPane,
        Dismiss,
        NextWaiting,
        NextThread,
        PreviousThread,
        NextTab,
        PreviousTab,
        ThreadAbove,
        ThreadBelow,
        ToggleTerminal,
        ClearTerminal,
        ShowKeys,
        ZoomIn,
        ZoomOut,
        ActualSize,
        CloseTabOrWindow,
        CloseWindow,
        Minimize,
        MinimizeAll,
        CloseAll,
        Dictate,
        ShowEmoji,
        ZoomWindow,
        FullScreen,
        About,
        Hide,
        HideOthers,
        ShowAll,
        Quit,
        Up,
        Down,
        GoIn,
        GoOut,
        Confirm,
        SubmitDialog,
        Complete,
        Talk
    ]
);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = meh, no_json)]
pub struct Pick(pub char);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = meh, no_json)]
pub struct OpenNth(pub usize);

fn parse_mock() -> Option<(app_state::MockLaunch, Option<shell::At>)> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    let value = |flag: &str| {
        args.windows(2)
            .find_map(|pair| (pair[0] == flag).then(|| pair[1].clone()))
    };
    let scenario_arg = value("--scenario");
    let link_scenario = args.iter().find_map(|arg| meh_client_mock::parse_link(arg));
    if !has("--mock") && !has("--demo") && scenario_arg.is_none() && link_scenario.is_none() {
        return None;
    }
    let scenario = scenario_arg
        .as_deref()
        .map(|name| {
            name.parse::<Scenario>().unwrap_or_else(|_| {
                let all: Vec<_> = Scenario::ALL.into_iter().map(Scenario::name).collect();
                eprintln!(
                    "unknown --scenario {name:?}. Choose one of: {}",
                    all.join(", ")
                );
                std::process::exit(2);
            })
        })
        .or(link_scenario)
        .unwrap_or_default();
    let pacing = if has("--instant") {
        Pacing::Instant
    } else {
        Pacing::Interactive
    };
    let theme = value("--theme")
        .and_then(|name| serde_json::from_value::<Theme>(serde_json::Value::String(name)).ok());
    let size = value("--size").and_then(|raw| {
        let (w, h) = raw.split_once('x')?;
        Some([w.parse::<f32>().ok()?, h.parse::<f32>().ok()?])
    });
    let at = value("--at").and_then(|name| match name.as_str() {
        "notifications" => Some(shell::At::Notifications),
        "automations" => Some(shell::At::Automations),
        "activity" => Some(shell::At::Activity),
        "new" => Some(shell::At::New(None)),
        "settings" | "general" => Some(shell::At::Settings(Page::General)),
        "devices" => Some(shell::At::Settings(Page::Devices)),
        "profiles" => Some(shell::At::Settings(Page::Profiles)),
        "projects" => Some(shell::At::Settings(Page::Projects)),
        "connectors" => Some(shell::At::Settings(Page::Connectors)),
        "skills" => Some(shell::At::Settings(Page::Skills)),
        "extensions" => Some(shell::At::Settings(Page::Extensions)),
        "advanced" => Some(shell::At::Settings(Page::Advanced)),
        _ => None,
    });
    Some((
        app_state::MockLaunch {
            scenario,
            pacing,
            theme,
            size,
        },
        at,
    ))
}

fn start(
    openings: Option<Openings>,
    zoom: zoom::Zoom,
    launching: startup_trace::StartupTrace,
    cx: &mut App,
) -> anyhow::Result<()> {
    gpui_kit::init(cx);
    theme::load_fonts(cx)?;
    #[cfg(all(debug_assertions, target_os = "macos"))]
    dock::show_own_icon();
    #[cfg(debug_assertions)]
    {
        let asked = |flag: &str| std::env::args().any(|argument| argument == flag);
        if asked("--slow") {
            cx.set_global(motion::Pace(motion::SLOWER));
        }
        if asked("--gallery") {
            gallery::open(cx);
            cx.activate(true);
            return Ok(());
        }
    }
    meh_app_web::web::start(cx)?;
    cx.bind_keys(keys::bindings());
    let (hub, initial_at) = match parse_mock() {
        Some((launch, at)) => (app_state::AppState::start_mock(launch, cx)?, at),
        None => (app_state::AppState::start(cx)?, None),
    };
    theme::apply(hub.read(cx).theme(), cx);
    let prefs = hub.read(cx).prefs.clone();
    zoom::start(zoom, prefs.zoom, cx);
    cx.set_reduce_motion(prefs.system_less_motion);
    menus::start(cx);
    cx.on_system_notification_response(|response, cx| {
        if app_state::hub(cx).read(cx).shut_out().is_some() {
            return;
        }
        let tag = notifications::Tag::read(&response.tag);
        if let (Some(notifications::Tag::Door(device)), Some(action)) = (tag, &response.action_id) {
            let hub = app_state::hub(cx);
            if action == app_state::NOT_MINE {
                return hub.update(cx, |hub, cx| hub.turn_away(device, cx));
            }
            hub.update(cx, |hub, cx| hub.approve(device, cx));
        }
        if let Some(notifications::Tag::SignIn(to)) = tag {
            app_state::hub(cx).update(cx, |hub, cx| {
                hub.signs_in_to = Some(to);
                cx.notify();
            });
        }
        shell::come_back(tag.and_then(notifications::Tag::opens), cx);
    });
    follow_openings(openings, cx);
    #[cfg(not(target_os = "macos"))]
    if !hub.read(cx).is_mock() {
        tray::start(&hub, cx);
    }
    let last = hub.clone();
    cx.on_app_quit(move |cx| {
        last.update(cx, |hub, cx| {
            hub.save(cx);
            hub.board.finish_keeping();
            hub.update_while_quitting();
        });
        async {}
    })
    .detach();
    cx.set_global(shell::Launch(Some(launching)));
    shell::Shell::open(initial_at, cx);
    cx.activate(true);
    Ok(())
}

fn follow_openings(openings: Option<Openings>, cx: &mut App) {
    let Some(mut openings) = openings else {
        return;
    };
    cx.spawn(async move |cx| {
        while let Some(opening) = openings.next().await {
            cx.update(|cx| {
                shell::come_back(None, cx);
                cx.activate(true);
            });
            opening.answer();
        }
    })
    .detach();
}

fn only_one() -> Option<Option<Openings>> {
    use meh_desktop::single_instance::{InstanceLock, claim};
    if parse_mock().is_some() {
        return Some(None);
    }
    #[cfg(debug_assertions)]
    if std::env::args().any(|argument| argument == "--gallery") {
        return Some(None);
    }
    #[cfg(windows)]
    let_another_come_to_the_front();
    match claim(&Folder::usual()) {
        Ok(InstanceLock::First(openings)) => Some(Some(openings)),
        Ok(InstanceLock::AlreadyOpen) => None,
        Err(error) => {
            tracing::warn!("exception.message" = %error, "couldn't tell if meh is open already");
            Some(None)
        }
    }
}

#[cfg(windows)]
fn let_another_come_to_the_front() {
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

fn main() {
    if let Some(why) = meh_link::release::unsupported_os_message() {
        eprintln!("{why}");
        std::process::exit(1);
    }
    if let Some(answered) = meh_desktop::ssh::answer_ssh() {
        std::process::exit(i32::from(!answered));
    }
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("meh {}", meh_link::release::VERSION);
        return;
    }
    #[cfg(target_os = "linux")]
    if !linux::is_there() {
        eprintln!("{}", linux::NO_DISPLAY);
        std::process::exit(1);
    }
    #[cfg(target_os = "linux")]
    linux::let_pages_draw();
    #[cfg(windows)]
    meh_app_web::webview_sandbox::folder::tidy();
    #[cfg(windows)]
    if let Some(home) = std::env::home_dir() {
        let _ = std::env::set_current_dir(home);
    }
    let is_mock = parse_mock().is_some();
    let telemetry = (!is_mock).then(|| meh_telemetry::start("meh-app"));
    let Some(openings) = only_one() else {
        eprintln!("meh is open already. Quit it first to run this one.");
        return;
    };
    if !is_mock && let Ok(prefs) = Folder::usual().load() {
        prefs.diagnostics.apply(prefs.install);
    }
    let launching = startup_trace::StartupTrace::start();
    let zoom = zoom::Zoom::default();
    let app = zoom.application().with_assets(logos::Assets);
    app.on_reopen(|cx| shell::come_back(None, cx));
    app.run(|cx| {
        if let Err(error) = start(openings, zoom, launching, cx) {
            let _kind = meh_telemetry::with_error_kind(error.root_cause());
            tracing::error!("exception.message" = format!("{error:#}"), "couldn't start");
            cx.quit();
        }
    });
    drop(telemetry);
}
