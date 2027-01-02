pub(crate) mod artifact;
pub(crate) mod automation;
pub(crate) mod media;
pub(crate) mod page;
pub(crate) mod panel;
pub(crate) mod screen;
pub(crate) mod shown_items;
pub(crate) mod space;
pub(crate) mod terminal;

use crate::{
    app_state::AppState, html_page::Frame, page::Page, panel::Region, screen::Screen, shell::Shell,
    ui, ui_inspector::InPage,
};
use gpui_kit::*;
use meh_app_web::web::Web;
use meh_client::{
    artifact_commands::ArtifactCommand,
    cards::{Card, CardId},
    conversation::Wants,
    drafts::Posted,
    files::Linked,
    html_page::RequestRef,
    tabs::{Key, Tab},
    webview_inbound::BlockRef,
};
use meh_link::api::{OnScreen, views::ReadThreadDetails};
use meh_proto::{
    event::ReplyTo,
    extension::ExtensionId,
    id::{SpaceId, ThreadId},
    pr::PULL_REQUEST_PANEL,
    ui::TERMINAL_PANEL,
};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc, sync::Arc};
use tokio::sync::oneshot;

pub(crate) const HEAVY_BYTES: usize = 64 * 1024 * 1024;

pub struct WebSurface {
    pub web: Rc<Web>,
    pub bounds: Region,
    pub names: Option<(InPage, Option<String>)>,
}

pub struct CardCtx<'w, 'a> {
    pub window: &'w mut Window,
    pub cx: &'a mut App,
}

pub struct RenderCardCtx<'a> {
    pub width: f32,
    pub is_expanded: bool,
    pub ambient_suppressed: bool,
    pub holes: &'a ui::Holes,
    pub spots: &'a ui::Spots,
    pub title: &'a str,
    pub has_trial_trouble: bool,
    pub gateway_trouble: Option<&'a str>,
    pub news: &'a [Tab],
    pub on_screen: &'a [OnScreen],
    pub total_things: usize,
    pub icon_of_screens: &'a dyn Fn(&str, &App) -> String,
}

pub struct OpenCardArgs<'a> {
    pub hub: Entity<AppState>,
    pub main_page: Entity<Page>,
    pub holes: ui::Holes,
    pub spots: ui::Spots,
    pub tab: Option<&'a Tab>,
    pub file_meta: Option<(String, u64)>,
    pub on_screen: &'a [OnScreen],
    pub total_things: usize,
    pub saved: Option<Value>,
    pub initial_at: Option<Value>,
    pub quiet: bool,
}

pub type MenuRun = Rc<dyn Fn(&mut Window, &mut App)>;

pub type PickerChange =
    Rc<dyn Fn(meh_client::picker::Choice, meh_client::picker::Choice, &mut Window, &mut App)>;

pub struct CardMenuLine {
    pub label: String,
    pub icon: Option<&'static str>,
    pub project_icon: Option<meh_client::project_icon::ProjectIcon>,
    pub on: bool,
    pub danger: bool,
    pub run: MenuRun,
}

pub struct PanelAction {
    pub thread: ThreadId,
    pub panel: String,
    pub at: Option<Value>,
    pub from: String,
    pub action: Value,
    pub said: Option<Posted>,
    pub html_reply: Option<(WeakEntity<Frame>, RequestRef, bool)>,
}

pub struct ArtifactExtensionAction {
    pub artifact: meh_proto::id::ArtifactId,
    pub extension: String,
    pub at: Option<Value>,
    pub from: String,
    pub action: Value,
}

pub struct ArtifactCardMenuState {
    pub history_open: bool,
    pub source_open: bool,
    pub eval_allowed: bool,
    pub glances: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtifactCardMenuAction {
    OpenHistory,
    OpenSource,
    ExportHtml,
    Reload,
    ToggleInspection,
}

pub struct ArtifactRestoreRequest {
    pub artifact: meh_proto::id::ArtifactId,
    pub version: meh_proto::artifact::ArtifactVersion,
    pub latest_version: u64,
    pub current_schema_version: u32,
    pub current_state_rev: u64,
    pub on_restored: MenuRun,
}

pub enum CardEvent {
    OpenTab {
        tab: Tab,
        expanded: bool,
    },
    OpenPage(String),
    OpenFile(String),
    OpenFileIn {
        thread: ThreadId,
        path: String,
    },
    OpenArtifact(meh_proto::id::ArtifactId),
    OpenChanges(String),
    OpenThread(ThreadId),
    DeleteSpace(SpaceId),
    CloseAutomation(meh_proto::id::AutomationId),
    OpenLink(String),
    OpenInBrowser {
        thread: ThreadId,
        url: String,
    },
    OpenExtensionSettings(ExtensionId),
    OpenPrompt {
        text: String,
        project: Option<meh_proto::id::ProjectId>,
        source: Option<(ExtensionId, String)>,
    },
    PageNavigated {
        from: Key,
        to: String,
    },
    AttachPicture(Arc<Image>),
    SayFromScreen {
        thread: ThreadId,
        things: Vec<String>,
        text: String,
        screen: Entity<Screen>,
    },
    ChangeArtifact(ArtifactCommand),
    ShowArtifactMenu {
        artifact: meh_proto::id::ArtifactId,
        thread: Option<ThreadId>,
        at: Point<Pixels>,
    },
    ExportArtifactHtml {
        summary: meh_proto::artifact::ArtifactSummary,
        files: std::collections::BTreeMap<String, Vec<u8>>,
        state: Value,
    },
    ArtifactCompose {
        thread: Option<ThreadId>,
        artifact: meh_proto::id::ArtifactId,
        name: String,
        action: meh_client::artifact_compose::ArtifactComposeAction,
        reply: RefCell<Option<oneshot::Sender<Result<(), String>>>>,
    },
    ConfirmArtifactRestore(Box<ArtifactRestoreRequest>),
    SayBelow(String),
    DraftNote {
        thread: ThreadId,
        text: String,
    },
    SaveFile(Linked),
    SaveBlock {
        at: BlockRef,
        page: Entity<Page>,
    },
    Copy(String),
    Done(String),
    ReplyTo {
        thread: ThreadId,
        reply_to: ReplyTo,
    },
    Toast {
        title: String,
        body: String,
    },
    Cant(String),
    ShowMenu {
        title: &'static str,
        at: Point<Pixels>,
        lines: Vec<CardMenuLine>,
    },
    PickIcon {
        opener: &'static str,
        current: Option<&'static str>,
        pick: crate::icon_picker::PickIcon,
    },
    ShowPicker {
        at: Point<Pixels>,
        choice: meh_client::picker::Choice,
        on_change: PickerChange,
    },
    Confirm {
        question: String,
        button: String,
        danger: bool,
        reply: RefCell<Option<oneshot::Sender<()>>>,
    },
    FocusMain,
    #[cfg(target_os = "linux")]
    ReleasePage,
    #[cfg(target_os = "linux")]
    WebShortcut(Box<dyn Action>),
    PageWants {
        page: Entity<Page>,
        thread: ThreadId,
        wants: Wants,
    },
    KeyFromPage {
        panel: String,
        key: String,
        modifiers: Modifiers,
    },
    FromPage {
        frame: WeakEntity<Frame>,
        request: RequestRef,
        event: Box<CardEvent>,
    },
    KeyUpInPage(String),
    CoverPressed,
    PagePressed,
    PageUsed,
    OpenArtifactExtension {
        artifact: meh_proto::id::ArtifactId,
        extension: String,
    },
    RunPanelAction(Box<PanelAction>),
    ReadThreadDetails {
        frame: WeakEntity<Frame>,
        request: RequestRef,
        read: ReadThreadDetails,
    },
}

pub trait OpenCard {
    fn state(&self, _cx: &App) -> Value {
        Value::Null
    }

    fn can_reopen(&self, _cx: &App) -> bool {
        true
    }

    fn memory_bytes(&self, _cx: &App) -> usize {
        0
    }

    fn shown(&mut self, _window: &mut Window, _cx: &mut App) {}

    fn hidden(&mut self, _window: &mut Window, _cx: &mut App) {}

    fn set_quiet(&mut self, _quiet: bool, _cx: &mut App) {}

    fn set_covered(&mut self, _is_covered: bool, _cx: &mut App) {}

    fn render(&mut self, ctx: &RenderCardCtx<'_>, window: &mut Window, cx: &mut App) -> AnyElement;

    fn header_action(&self, _ctx: &RenderCardCtx<'_>, _cx: &mut App) -> Option<AnyElement> {
        None
    }

    fn header_action_width(&self, _is_expanded: bool, _cx: &App) -> f32 {
        30.
    }

    fn artifact_menu_state(&self, _cx: &App) -> Option<ArtifactCardMenuState> {
        None
    }

    fn run_artifact_menu_action(
        &mut self,
        _action: ArtifactCardMenuAction,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    fn surface(&self, _cx: &App) -> Option<WebSurface> {
        None
    }

    fn why_old(&self, _cx: &App) -> Option<String> {
        None
    }

    fn block_page(&self, _cx: &App) -> Option<Entity<Page>> {
        None
    }

    fn ambient_reply(&self, _cx: &App) -> Option<ReplyTo> {
        None
    }

    fn shows_threads(&self, _cx: &App) -> Vec<ThreadId> {
        vec![]
    }

    fn open_at(&mut self, _at: Value, _window: &mut Window, _cx: &mut App) {}

    fn focus_find(&mut self, _window: &mut Window, _cx: &mut App) -> bool {
        false
    }

    fn reconnected(&mut self, _window: &mut Window, _cx: &mut App) {}

    #[cfg(test)]
    fn shows_header_ask_for_test(
        &self,
        _is_expanded: bool,
        _ambient_suppressed: bool,
        _cx: &App,
    ) -> bool {
        false
    }

    #[cfg(test)]
    fn trigger_header_ask_for_test(
        &self,
        _is_expanded: bool,
        _ambient_suppressed: bool,
        _cx: &mut App,
    ) -> bool {
        false
    }
}

impl<'w, 'a> Card<CardCtx<'w, 'a>> for Box<dyn OpenCard> {
    fn state(&self, ctx: &CardCtx<'w, 'a>) -> Value {
        (**self).state(ctx.cx)
    }

    fn can_reopen(&self, ctx: &CardCtx<'w, 'a>) -> bool {
        (**self).can_reopen(ctx.cx)
    }

    fn memory_bytes(&self, ctx: &CardCtx<'w, 'a>) -> usize {
        (**self).memory_bytes(ctx.cx)
    }

    fn shown(&mut self, ctx: &mut CardCtx<'w, 'a>) {
        (**self).shown(ctx.window, ctx.cx);
    }

    fn hidden(&mut self, ctx: &mut CardCtx<'w, 'a>) {
        (**self).hidden(ctx.window, ctx.cx);
    }
}

pub fn open(
    id: &CardId,
    args: OpenCardArgs<'_>,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> Option<Box<dyn OpenCard>> {
    if let Key::Artifact(artifact) = &id.key {
        return Some(Box::new(artifact::ArtifactCard::open(
            id.thread, *artifact, args, window, cx,
        )));
    }
    let thread = id.thread?;
    match &id.key {
        Key::Overview | Key::Subthread(_) | Key::Artifact(_) => None,
        Key::Tool(name) if name == TERMINAL_PANEL => Some(Box::new(terminal::TerminalCard::open(
            thread, args, window, cx,
        ))),
        Key::Tool(name) => Some(Box::new(panel::PanelCard::open(
            thread,
            name.clone(),
            args,
            window,
            cx,
        ))),
        Key::PullRequest(pr) => {
            let mut args = args;
            if args.initial_at.is_none() {
                args.initial_at = Some(json!({ "pr": pr }));
            }
            Some(Box::new(panel::PanelCard::open(
                thread,
                PULL_REQUEST_PANEL.to_owned(),
                args,
                window,
                cx,
            )))
        }
        Key::Screen { by, id: screen_id } => {
            screen::ScreenCard::open(thread, by.clone(), screen_id.clone(), args, window, cx)
                .map(|card| Box::new(card) as Box<dyn OpenCard>)
        }
        Key::Page(url) => page::PageCard::open(thread, url.clone(), args, window, cx)
            .map(|card| Box::new(card) as Box<dyn OpenCard>),
        Key::Block { .. } | Key::File(_) | Key::Picture(_) | Key::Gallery(_) => {
            media::MediaCard::open(thread, id.key.clone(), args, window, cx)
                .map(|card| Box::new(card) as Box<dyn OpenCard>)
        }
        Key::Space(panel) => space::SpaceCard::open(thread, *panel, args, window, cx)
            .map(|card| Box::new(card) as Box<dyn OpenCard>),
        Key::Automation(auto_id) => Some(Box::new(automation::AutomationCard::open(
            *auto_id, args, window, cx,
        ))),
        Key::Things => Some(Box::new(shown_items::ThingsCard::open(
            thread, args, window, cx,
        ))),
    }
}

pub(crate) fn watch<T: EventEmitter<CardEvent> + 'static>(
    entity: &Entity<T>,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> [Subscription; 2] {
    let events = cx.subscribe_in(entity, window, |shell, _, event, window, cx| {
        shell.handle_card_event(event, window, cx);
    });
    let changed = cx.observe(entity, |_, _, cx| cx.notify());
    [events, changed]
}
