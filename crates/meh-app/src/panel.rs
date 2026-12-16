//! The side panel. Its tools run on the thread's computer and say what to show; this
//! draws it (PX4). It opens when you ask, and never by itself (V6).

use crate::{
    large::Large,
    look::{Look, look},
    motion,
    names::Named as _,
    over::then,
    page::BlockRef,
    preview::Preview,
    shell::{At, Shell, sentence},
    terminal::Terminal,
    ui::{self, Weight, mono},
    web::Web,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::input::{Input, InputEvent, InputState},
    *,
};
use meh_proto::{
    id::ThreadId,
    ui::{Button, Does, Icon, Row, Tab, View},
};
use serde_json::{Value, json};
use std::{cell::Cell, collections::BTreeMap, rc::Rc, time::Duration};

const NARROWEST: f32 = 300.;
/// The least a conversation can be read in, next to an open panel.
const READABLE: f32 = 320.;
const USUAL: f32 = 440.;

#[derive(Default)]
pub struct Side {
    thread: Option<ThreadId>,
    tabs: Vec<Tab>,
    view: Option<View>,
    trouble: Option<String>,
    /// What was opened in the tool, such as one file's diff. Kept so it can be drawn
    /// again when something changes.
    looking: Value,
    /// The thread's last event this shows, and the one it was asked for at.
    seen: u64,
    /// Whether the thread's computer could be asked, last time anyone looked.
    there: Option<bool>,
    /// The next terminal comes back by itself, so it mustn't take the keyboard.
    quiet: bool,
    asking: Option<Task<()>>,
    waiting: bool,
    fields: BTreeMap<String, Entity<InputState>>,
    terminal: Option<Entity<Terminal>>,
    pub preview: Option<Preview>,
    /// Over whichever tool is open.
    pub large: Option<Large>,
    scroll: ScrollHandle,
}

/// Used while the thread's computer hasn't said. The real list comes from there.
const USUAL_TABS: [(&str, &str); 6] = [
    ("changes", "Changes"),
    ("terminal", "Terminal"),
    ("preview", "Preview"),
    ("files", "Files"),
    ("usage", "Usage"),
    ("info", "Info"),
];

fn tab_icon(id: &str) -> &'static str {
    match id {
        "changes" => "file-diff",
        "terminal" => "terminal",
        "preview" => "app-window",
        "files" => "file",
        "usage" => "chart-column",
        "info" => "info",
        _ => "puzzle",
    }
}

struct Dragging;
impl Render for Dragging {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Side {
    /// The panel's web views, and where each goes if it's on screen.
    pub fn webs(&self, cx: &App) -> Vec<(Rc<Web>, Rc<Cell<Option<Bounds<Pixels>>>>)> {
        let preview = self
            .preview
            .as_ref()
            .map(|preview| (preview.web().clone(), preview.bounds.clone()));
        let large = self
            .large
            .as_ref()
            .map(|large| (large.web(cx), large.bounds.clone()));
        preview.into_iter().chain(large).collect()
    }

    pub fn let_go(&self, cx: &App) {
        self.webs(cx).iter().for_each(|(web, _)| web.let_go());
    }
}

impl Shell {
    /// You went to another thread, or somewhere without a panel.
    pub fn side_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let thread = match self.at {
            At::Thread(thread) => Some(thread),
            _ => None,
        };
        if self.side.thread == thread {
            return;
        }
        let preview = self.side.preview.take();
        if let Some(preview) = &preview {
            preview.bounds.set(None);
        }
        self.side = Side {
            thread,
            preview,
            ..Side::default()
        };
        if thread.is_some() {
            self.ask_tabs(window, cx);
            self.show_tool(Value::Null, window, cx);
        }
    }

    /// What's open listens to something that's gone. Show it again once its computer is
    /// there.
    pub fn side_lost(&mut self) {
        self.side.there = Some(false);
    }

    fn side_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.side.terminal.take();
        self.side.quiet = !open.is_some_and(|open| open.focus_handle(cx).is_focused(window));
        self.ask_tabs(window, cx);
        self.show_tool(self.side.looking.clone(), window, cx);
    }

    fn ask_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(thread), Some(link)) = (self.side.thread, self.link(cx)) else {
            return;
        };
        self.ask_either(link.tabs(thread), window, cx, move |shell, tabs, _, _| {
            if let (Ok(tabs), true) = (tabs, shell.side.thread == Some(thread)) {
                shell.side.tabs = tabs;
            }
        });
    }

    /// Something happened in the thread: what's open may be out of date.
    pub fn side_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.side.thread else {
            return;
        };
        let hub = self.hub.read(cx);
        let worker = hub.index.threads.get(&thread).map(|listed| listed.worker);
        let info = worker.and_then(|worker| hub.index.workers.get(&worker));
        let there = hub.cut_off().is_none() && info.is_some_and(|info| info.online);
        if self.side.there.replace(there) == Some(false) && there {
            return self.side_back(window, cx);
        }
        let Some(seq) = self
            .hub
            .read(cx)
            .index
            .threads
            .get(&thread)
            .map(|listed| listed.summary.seq)
        else {
            return;
        };
        if seq == self.side.seen || self.side.asking.is_some() {
            return;
        }
        // At most every couple of seconds: an agent can do a lot at once.
        self.side.seen = seq;
        self.side.asking = Some(cx.spawn_in(window, async move |shell, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                shell.side.asking = None;
                shell.ask_tabs(window, cx);
                let live = matches!(
                    shell.side.view,
                    Some(View::Terminal { .. } | View::Page { .. })
                );
                let typing = shell
                    .side
                    .fields
                    .values()
                    .any(|field| !field.read(cx).value().is_empty());
                if !live && !typing {
                    let looking = shell.side.looking.clone();
                    shell.show_tool(looking, window, cx);
                }
                // Something may have happened during the wait.
                shell.side_changed(window, cx);
            });
        }));
    }

    pub fn open_tool(
        &mut self,
        id: &str,
        action: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.keep(cx, |kept| kept.panel = Some(id.to_owned()));
        self.side.large = None;
        self.side.view = None;
        self.side.trouble = None;
        self.side.quiet = false;
        self.side.scroll = ScrollHandle::new();
        self.show_tool(action, window, cx);
    }

    fn toggle_tool(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.large.is_none() && self.kept.panel.as_deref() == Some(id) {
            self.keep(cx, |kept| kept.panel = None);
            self.side.view = None;
            self.focus_main(window, cx);
        } else {
            self.open_tool(id, Value::Null, window, cx);
        }
    }

    /// Look at something in the open tool.
    fn show_tool(&mut self, action: Value, window: &mut Window, cx: &mut Context<Self>) {
        self.side.looking = action.clone();
        self.run_tool(action, window, cx);
    }

    /// Do something in the open tool, and show what it looks like after.
    fn run_tool(&mut self, action: Value, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(thread), Some(tool), Some(link)) =
            (self.side.thread, self.kept.panel.clone(), self.link(cx))
        else {
            return;
        };
        self.side.waiting = true;
        let asked = link.panel(thread, tool.clone(), action);
        self.ask_either(asked, window, cx, move |shell, shown, window, cx| {
            if shell.side.thread != Some(thread) || shell.kept.panel.as_ref() != Some(&tool) {
                return;
            }
            shell.side.waiting = false;
            match shown {
                Ok(shown) => {
                    if let Some(toast) = shown.toast {
                        shell.toast(toast, None, cx);
                    }
                    shell.side.trouble = None;
                    shell.set_view(shown.view, window, cx);
                }
                // With something on screen, the reason belongs beside it.
                Err(error) if shell.side.view.is_some() => shell.toast(sentence(&error), None, cx),
                Err(error) => shell.side.trouble = Some(sentence(&error)),
            }
        });
        cx.notify();
    }

    fn set_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(link), Some(worker), Some(thread)) =
            (self.link(cx), self.worker(cx), self.side.thread)
        else {
            return;
        };
        match &view {
            View::Terminal { terminal } => {
                let same = self
                    .side
                    .terminal
                    .as_ref()
                    .is_some_and(|open| open.read(cx).id == *terminal);
                if !same {
                    let open = cx.new(|cx| Terminal::new(link, worker, terminal.clone(), cx));
                    if !std::mem::take(&mut self.side.quiet) {
                        open.focus_handle(cx).focus(window, cx);
                    }
                    self.side.terminal = Some(open);
                }
            }
            View::Page { url } => {
                if self.side.preview.is_none() {
                    match Preview::new(window, cx) {
                        Ok(preview) => self.side.preview = Some(preview),
                        Err(error) => return self.side.trouble = Some(error.to_string()),
                    }
                }
                if let Some(preview) = &mut self.side.preview {
                    preview.show(&link, thread, url.as_deref(), window, cx);
                }
            }
            _ => {}
        }
        self.side.view = Some(view);
    }

    /// The conversation points at a file, a subthread or an attachment.
    pub fn open_from_page(
        &mut self,
        name: &str,
        detail: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match name {
            "thread" => {
                if let Ok(thread) = detail.parse() {
                    self.go(At::Thread(thread), window, cx);
                }
            }
            "changes" if detail.is_empty() => self.open_tool("changes", Value::Null, window, cx),
            "changes" => {
                self.open_tool("changes", json!({"do": "diff", "path": detail}), window, cx)
            }
            "file" => self.open_tool("files", json!({"path": detail}), window, cx),
            "attachment" => {
                let at = detail
                    .split_once('/')
                    .and_then(|(seq, index)| seq.parse().ok().zip(index.parse().ok()));
                if let Some((seq, index)) = at {
                    self.open_large(BlockRef { seq, index }, window, cx);
                }
            }
            _ => {}
        }
    }

    pub fn render_side(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.side.thread.is_none() {
            return vec![];
        }
        let look = look(cx);
        let usual = || {
            USUAL_TABS
                .map(|(id, name)| Tab {
                    id: id.into(),
                    name: name.into(),
                    badge: None,
                })
                .to_vec()
        };
        let tabs = if self.side.tabs.is_empty() {
            usual()
        } else {
            self.side.tabs.clone()
        };
        let open = self.kept.panel.clone();
        let icons = tabs.iter().map(|tab| {
            let id = tab.id.clone();
            let on = open.as_ref() == Some(&tab.id) && self.side.large.is_none();
            let label = tab.badge.map_or_else(
                || tab.name.clone(),
                |count| format!("{}, {count}", tab.name),
            );
            ui::icon_button(
                SharedString::from(format!("tool-{id}")),
                tab_icon(&id),
                label,
                &self.holes,
                cx,
            )
            .relative()
            .size(px(32.))
            .when(on, |button| button.bg(look.raise_2))
            .when_some(tab.badge.filter(|count| *count > 0), |button, count| {
                button.child(
                    div()
                        .absolute()
                        .top(px(1.))
                        .right(px(1.))
                        .min_w(px(14.))
                        .h(px(14.))
                        .px(px(3.))
                        .rounded_full()
                        .bg(look.raise_3)
                        .text_color(look.text)
                        .text_size(px(9.5))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(if count > 99 {
                            "99+".to_owned()
                        } else {
                            count.to_string()
                        }),
                )
            })
            .on_click(cx.listener(move |shell, _, window, cx| shell.toggle_tool(&id, window, cx)))
        });
        let strip = div()
            .flex()
            .flex_none()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .w(px(42.))
            .pt(px(8.))
            .bg(look.rail)
            .children(icons)
            .into_any_element();
        if self.side.large.is_some() {
            return vec![self.render_tool(String::new(), window, cx), strip];
        }
        let Some(open) = open else { return vec![strip] };
        let name = tabs
            .iter()
            .find(|tab| tab.id == open)
            .map(|tab| tab.name.clone())
            .unwrap_or_default();
        vec![self.render_tool(name, window, cx), strip]
    }

    /// What the conversation and an open panel share.
    fn room_beside(&self, window: &Window) -> f32 {
        let sidebar = if self.kept.sidebar_hidden { 0. } else { 252. };
        f32::from(window.viewport_size().width) - 42. - sidebar
    }

    /// Whether the panel has the conversation's place too: because you asked for that,
    /// or because there's no room for both.
    pub fn is_side_alone(&self, window: &Window) -> bool {
        match &self.side.large {
            Some(large) if large.wide => true,
            None if self.kept.panel.is_none() => false,
            _ => self.side.thread.is_some() && self.room_beside(window) < READABLE + NARROWEST,
        }
    }

    fn render_tool(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        // Leaves the conversation room to breathe, whatever width was kept.
        let most = self.room_beside(window) * 0.62;
        let width = self
            .kept
            .panel_width
            .unwrap_or(USUAL)
            .clamp(NARROWEST, most.max(NARROWEST));
        let large = self.side.large.as_ref();
        let wide = self.is_side_alone(window);
        let name = large.map_or(name, |large| large.name.clone());
        let deep = large.is_none() && !self.side.looking.is_null();
        // With no room for both, it fills the window whatever you'd choose.
        let buttons = large
            .filter(|large| large.wide || !wide)
            .map(|large| self.large_buttons(large, cx));
        let edge = div()
            .id("panel-edge")
            .absolute()
            .left(px(-3.))
            .top_0()
            .bottom_0()
            .w(px(6.))
            .cursor(CursorStyle::ResizeLeftRight)
            .on_drag((), |(), _, _, cx| cx.new(|_| Dragging));
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(44.))
            .pl(px(if deep { 8. } else { 16. }))
            .pr(px(8.))
            .when(deep, |head| {
                head.child(
                    ui::icon_button("tool-back", "arrow-left", "Back", &self.holes, cx).on_click(
                        cx.listener(|shell, _, window, cx| {
                            let up = shell.looking_up();
                            shell.show_tool(up, window, cx);
                        }),
                    ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(15.))
                    .child(name),
            )
            .children(buttons)
            .child(
                ui::icon_button("tool-close", "x", "Close", &self.holes, cx).on_click(cx.listener(
                    |shell, _, window, cx| {
                        if shell.side.large.is_some() {
                            return shell.close_large(window, cx);
                        }
                        let open = shell.kept.panel.clone().unwrap_or_default();
                        shell.toggle_tool(&open, window, cx);
                    },
                )),
            );
        let view = self.side.view.clone();
        let body = match (view, &self.side.trouble) {
            _ if self.side.large.is_some() => self
                .side
                .large
                .as_ref()
                .map_or_else(|| div().into_any_element(), Large::render),
            (_, Some(trouble)) => div()
                .px(px(16.))
                .child(ui::quiet(trouble.clone(), cx))
                .into_any_element(),
            (Some(View::Terminal { .. }), _) => self.render_terminal(cx),
            (Some(View::Page { .. }), _) => match &self.side.preview {
                Some(preview) => preview.render(&self.holes, cx),
                None => div().into_any_element(),
            },
            (Some(view), _) => div()
                .id("tool")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.side.scroll)
                .vertical_scrollbar(&self.side.scroll)
                .px(px(16.))
                .pb(px(20.))
                .child(self.render_view(&view, "v".into(), window, cx))
                // The app's own page, which the panel's computer knows nothing about.
                .when(self.kept.panel.as_deref() == Some("usage"), |body| {
                    body.child(
                        div()
                            .id("all-usage")
                            .role(Role::Link)
                            .named("All usage, by profile and project")
                            .tab_index(0)
                            .pt(px(18.))
                            .text_size(px(13.))
                            .text_color(look.quiet)
                            .underline()
                            .cursor_pointer()
                            .hover(|style| style.text_color(look.text))
                            .child("All usage, by profile and project")
                            .on_click(cx.listener(|shell, _, window, cx| {
                                shell.go(At::Usage, window, cx);
                            })),
                    )
                })
                .into_any_element(),
            (None, _) => div().into_any_element(),
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .map(|panel| {
                if wide {
                    panel.flex_1().min_w_0()
                } else {
                    panel.flex_none().w(px(width))
                }
            })
            .h_full()
            .bg(look.deep)
            .child(head)
            .child(div().flex_1().min_h_0().child(body))
            .when(!wide, |panel| panel.child(edge))
            .on_drag_move(cx.listener(move |shell, event: &DragMoveEvent<()>, _, cx| {
                let wanted = f32::from(event.bounds.right() - event.event.position.x);
                shell.keep(cx, |kept| {
                    kept.panel_width = Some(wanted.clamp(NARROWEST, most.max(NARROWEST)))
                });
            }))
            .into_any_element()
    }

    /// Where Back goes: the folder a file is in, or the tool's first view.
    fn looking_up(&self) -> Value {
        let path = self.side.looking.get("path").and_then(Value::as_str);
        let parent = path
            .filter(|_| self.side.looking.get("do").is_none())
            .and_then(|path| path.rsplit_once('/'));
        parent.map_or(Value::Null, |(parent, _)| json!({"path": parent}))
    }

    fn render_terminal(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(terminal) = self.side.terminal.clone() else {
            return div().into_any_element();
        };
        if !terminal.read(cx).closed {
            return terminal.into_any_element();
        }
        div()
            .p(px(16.))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(10.))
            .child(ui::quiet("This terminal closed.", cx))
            .child(
                ui::button("new-terminal", "Open a terminal", Weight::Plain, cx).on_click(
                    cx.listener(|shell, _, window, cx| {
                        shell.side.terminal = None;
                        shell.show_tool(Value::Null, window, cx);
                    }),
                ),
            )
            .into_any_element()
    }

    /// `key` is where this is in the view, so ids are steady from one drawing to the next.
    fn render_view(
        &mut self,
        view: &View,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        match view {
            View::Column { children } => {
                let children: Vec<_> = children
                    .iter()
                    .enumerate()
                    .map(|(at, child)| self.render_view(child, format!("{key}.{at}"), window, cx))
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .children(children)
                    .into_any_element()
            }
            View::Heading { text } => ui::label(text.clone(), cx).pt(px(6.)).into_any_element(),
            View::Text { text } => div()
                .text_size(px(13.5))
                .line_height(relative(1.5))
                .child(text.clone())
                .into_any_element(),
            View::Quiet { text } => ui::quiet(text.clone(), cx)
                .line_height(relative(1.5))
                .into_any_element(),
            View::Facts { rows } => div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .children(rows.iter().map(|(name, value)| {
                    let is_code = name == "Branch" || name == "Folder";
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(ui::label(name.clone(), cx))
                        .child(if is_code {
                            mono(value.clone())
                        } else {
                            div().text_size(px(13.5)).child(value.clone())
                        })
                }))
                .into_any_element(),
            View::Rows { rows } => {
                let rows: Vec<_> = rows
                    .iter()
                    .enumerate()
                    .map(|(at, row)| self.render_view_row(row, format!("{key}.{at}"), cx))
                    .collect();
                div().flex().flex_col().children(rows).into_any_element()
            }
            View::Diff { path, text } => render_diff(path, text, &key, &look),
            View::Code { path, text } => render_code(path, text, &key, &look),
            View::Buttons { buttons } => {
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .children(buttons.iter().enumerate().map(|(at, button)| {
                        self.render_view_button(button, format!("{key}.{at}"), cx)
                    }))
                    .into_any_element()
            }
            View::Input {
                placeholder,
                button,
                action,
            } => {
                let field = self.view_field(&key, placeholder, action, window, cx);
                let send = (key.clone(), action.clone());
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().child(Input::new(&field)))
                    .child(
                        ui::button(
                            SharedString::from(format!("send-{key}")),
                            button.clone(),
                            Weight::Plain,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |shell, _, window, cx| {
                                shell.send_field(&send.0, &send.1, window, cx)
                            },
                        )),
                    )
                    .into_any_element()
            }
            View::Bars {
                label,
                values,
                first,
                last,
            } => {
                let say = |at: usize| meh_client::words::tokens(values[at].max(0.) as u64);
                render_bars(label, values, [first, last], say, &self.holes, cx)
            }
            View::Meter { label, percent } => {
                // Another thread's isn't this one's having moved.
                render_meter(format!("{:?}.{key}", self.at), label, *percent, cx)
            }
            View::Nothing { title, text } => div()
                .pt(px(48.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
                .child(ui::quiet(text.clone(), cx).text_center())
                .into_any_element(),
            // These fill the panel, and are drawn by whoever asked.
            View::Terminal { .. } | View::Page { .. } => div().into_any_element(),
        }
    }

    fn view_field(
        &mut self,
        key: &str,
        placeholder: &str,
        action: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(field) = self.side.fields.get(key) {
            return field.clone();
        }
        let placeholder = placeholder.to_owned();
        let field = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let send = (key.to_owned(), action.clone());
        cx.subscribe_in(&field, window, move |shell, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                shell.send_field(&send.0, &send.1, window, cx);
            }
        })
        .detach();
        self.side.fields.insert(key.to_owned(), field.clone());
        field
    }

    fn send_field(
        &mut self,
        key: &str,
        action: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.side.fields.get(key).cloned() else {
            return;
        };
        let text = field.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let mut action = action.clone();
        action["text"] = Value::String(text);
        field.update(cx, |field, cx| field.set_value("", window, cx));
        self.run_tool(action, window, cx);
    }

    fn render_view_button(
        &self,
        button: &Button,
        key: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let weight = if button.primary {
            Weight::Main
        } else {
            Weight::Plain
        };
        let (does, confirm, label) = (
            button.does.clone(),
            button.confirm.clone(),
            button.label.clone(),
        );
        ui::button(
            SharedString::from(format!("does-{key}")),
            label.clone(),
            weight,
            cx,
        )
        .when(self.side.waiting, |button| button.opacity(0.6))
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            match (&does, &confirm) {
                (Does::Link(url), _) => shell.open_link(url, window, cx),
                // Once is enough.
                (Does::Action(_), _) if shell.side.waiting => {}
                (Does::Action(action), None) => shell.run_tool(action.clone(), window, cx),
                (Does::Action(action), Some(question)) => {
                    let action = action.clone();
                    let run = then(
                        move |shell: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                            shell.run_tool(action.clone(), window, cx);
                        },
                    );
                    shell.confirm(question.clone(), "", &label, run, window, cx);
                }
            }
        }))
        .into_any_element()
    }

    fn render_view_row(&self, row: &Row, key: String, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let icon = row.icon.map(|icon| {
            let (name, colour) = match icon {
                Icon::Folder => ("folder", look.quiet),
                Icon::File => ("file", look.faint),
                Icon::Passed => ("check", look.quiet),
                Icon::Failed => ("x", look.failed),
                Icon::Running => ("loader-circle", look.running),
                Icon::Skipped => ("minus", look.faint),
                Icon::Person => ("user", look.quiet),
            };
            ui::icon(name).size(px(14.)).text_color(colour)
        });
        let title = if row.mono {
            mono(row.title.clone())
        } else {
            div().text_size(px(13.5)).child(row.title.clone())
        };
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_h(px(28.))
            .children(icon)
            .child(title.flex_1().min_w_0().truncate())
            .when(!row.detail.is_empty(), |head| {
                head.child(
                    div()
                        .flex_none()
                        .text_color(look.faint)
                        .text_size(px(12.5))
                        .child(row.detail.clone()),
                )
            })
            .when_some(row.counts, |head, (added, removed)| {
                head.child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(px(6.))
                        .font_family(crate::look::MONO)
                        .text_size(px(12.))
                        .child(div().text_color(look.added).child(format!("+{added}")))
                        .child(div().text_color(look.removed).child(format!("−{removed}"))),
                )
            });
        let buttons = (!row.buttons.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .pt(px(4.))
                .pb(px(8.))
                .children(row.buttons.iter().enumerate().map(|(at, button)| {
                    self.render_view_button(button, format!("{key}.b{at}"), cx)
                }))
        });
        let body = row.body.clone().map(|body| {
            div()
                .pb(px(6.))
                .pl(px(22.))
                .text_size(px(13.))
                .text_color(look.quiet)
                .line_height(relative(1.5))
                .child(body)
        });
        let line = div()
            .id(SharedString::from(format!("row-{key}")))
            .pl(px(row.indent as f32 * 16.))
            .rounded(px(6.))
            .child(head)
            .children(body)
            .children(buttons);
        match row.open.clone() {
            Some(open) => line
                .role(Role::Button)
                .named(row.title.clone())
                .tab_index(0)
                .mx(px(-8.))
                .px(px(8.))
                .cursor_pointer()
                .hover(|style| style.bg(look.pick))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.show_tool(open.clone(), window, cx)
                }))
                .into_any_element(),
            None => line.into_any_element(),
        }
    }
}

/// Added is blue and removed is orange, with their signs, so it reads without telling
/// red from green.
fn render_diff(path: &str, text: &str, key: &str, look: &Look) -> AnyElement {
    let mut header = true;
    let lines: Vec<_> = text
        .lines()
        .filter_map(|line| {
            // Git's own header says what the panel already does.
            if line.starts_with("@@") {
                header = false;
            } else if header {
                return None;
            }
            let (back, front) = match line.bytes().next() {
                Some(b'+') => (Some(look.added_row), look.text),
                Some(b'-') => (Some(look.removed_row), look.text),
                Some(b'@') => (None, look.faint),
                Some(b'\\') => (None, look.faint),
                _ => (None, look.code),
            };
            Some((line.replace('\t', "    "), back, front))
        })
        .collect();
    let empty = lines.is_empty();
    code_box(path, key, look)
        .when(empty, |lines_| {
            lines_.child(
                div()
                    .px(px(12.))
                    .text_color(look.quiet)
                    .child("Nothing to show: it may be a binary file."),
            )
        })
        .child(line_list(key, lines))
        .into_any_element()
}

fn render_code(path: &str, text: &str, key: &str, look: &Look) -> AnyElement {
    let lines = text
        .lines()
        .map(|line| (line.replace('\t', "    "), None, look.code))
        .collect();
    code_box(path, key, look)
        .child(line_list(key, lines))
        .into_any_element()
}

fn code_box(path: &str, key: &str, look: &Look) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("code-{key}")))
        .flex()
        .flex_col()
        .mx(px(-16.))
        .child(
            mono(path.to_owned())
                .px(px(16.))
                .pb(px(8.))
                .text_color(look.quiet),
        )
}

/// Only the lines on screen are drawn, so a long file costs no more than a short one.
fn line_list(key: &str, lines: Vec<(String, Option<Rgba>, Rgba)>) -> impl IntoElement {
    let count = lines.len();
    let lines = Rc::new(lines);
    let height = px((count as f32 * 19.).min(2400.));
    uniform_list(
        SharedString::from(format!("lines-{key}")),
        count,
        move |range, _, _| {
            range
                .map(|at| {
                    let (text, back, front) = &lines[at];
                    div()
                        .h(px(19.))
                        .px(px(16.))
                        .whitespace_nowrap()
                        .font_family(crate::look::MONO)
                        .text_size(px(12.))
                        .text_color(*front)
                        .when_some(*back, |line, back| line.bg(back))
                        .child(text.clone())
                })
                .collect()
        },
    )
    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
    .h(height)
    .w_full()
}

/// One bar per turn or day, the latest brightest. No colour, which is for state (V1).
/// `say` is what a bar stands for, while the mouse is on it.
pub fn render_bars(
    label: &str,
    values: &[f64],
    [first, last]: [&str; 2],
    say: impl Fn(usize) -> String,
    holes: &ui::Holes,
    cx: &App,
) -> AnyElement {
    let look = look(cx);
    let most = values
        .iter()
        .copied()
        .fold(0., f64::max)
        .max(f64::MIN_POSITIVE);
    let latest = values.len().saturating_sub(1);
    let bars = values.iter().enumerate().map(|(at, value)| {
        let share = (value / most).clamp(0., 1.) as f32;
        let colour = if at == latest { look.quiet } else { look.bar };
        // All of the column answers to the mouse, however low its bar is.
        div()
            .id(("bar", at))
            .group("bar")
            .flex_1()
            .h_full()
            .flex()
            .items_end()
            .tooltip(ui::tip(say(at), holes))
            .child(
                div()
                    .w_full()
                    .h(relative(share.max(0.02)))
                    .rounded_t(px(3.))
                    .bg(colour)
                    .group_hover("bar", |bar| bar.bg(look.text)),
            )
    });
    div()
        // Few bars stay narrow, and the dates stay under the first and last of them.
        .max_w(px(values.len() as f32 * 50.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(ui::label(label.to_owned(), cx).whitespace_nowrap())
        .child(
            div()
                .h(px(84.))
                .flex()
                .items_end()
                .gap(px(4.))
                .children(bars),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .child(ui::quiet(first.to_owned(), cx).text_size(px(12.)))
                .child(ui::quiet(last.to_owned(), cx).text_size(px(12.))),
        )
        .into_any_element()
}

/// The label has the number in it, so the ID is what says it's the same meter.
pub fn render_meter(
    id: impl Into<SharedString>,
    label: &str,
    percent: f64,
    cx: &App,
) -> AnyElement {
    let look = look(cx);
    let share = (percent / 100.).clamp(0., 1.) as f32;
    div()
        .id(id.into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .role(Role::Meter)
        .aria_label(label.to_owned())
        .child(div().text_size(px(13.5)).child(label.to_owned()))
        .child(
            div()
                .h(px(6.))
                .rounded_full()
                .bg(look.raise_3)
                .child(motion::follow(
                    div().h_full().rounded_full().bg(look.quiet),
                    "level",
                    share,
                    |level, share| level.w(relative(share)),
                    cx,
                )),
        )
        .into_any_element()
}
