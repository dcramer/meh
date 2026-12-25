use super::TERMINAL;
use crate::{
    launching::shown_once_drawn,
    shell::Shell,
    terminal::Terminal,
    ui::{self, Weight, sentence},
};
use gpui_kit::*;
use meh_client::{opening::Opening, tabs::Key};
use meh_link::api::views::{Looked, Saw};
use meh_proto::ui::{Around, View};
use serde_json::Value;
use std::sync::Arc;

impl Shell {
    pub(super) fn is_terminal_shown(&self) -> bool {
        self.side.tool().as_deref() == Some(TERMINAL)
    }

    pub(super) fn start_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(thread), Some(live)) = (self.side.thread, self.live(cx)) else {
            return;
        };
        if !self.is_side_open() || !self.has_started(cx) {
            return;
        }
        let opening = Opening::of_panel(TERMINAL, self.side.view.is_none());
        let asked = opening.within(|| live.opens_terminal(thread));
        self.side.starting = Some(cx.spawn_in(window, async move |shell, cx| {
            let answer = asked.await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                shell.side.starting = None;
                cx.notify();
                match answer {
                    Ok(shown) => {
                        shell.side.trouble = None;
                        opening.within(|| shell.shows_terminal(shown.view, window, cx));
                        shown_once_drawn(opening, window, cx);
                    }
                    Err(error) => {
                        let hub = shell.hub.read(cx);
                        let why = hub.why(&error);
                        opening.failed(hub.fails_as());
                        match shell.side.view.is_none() {
                            true => shell.side.trouble = Some(sentence(&why)),
                            false => shell.failed("Couldn't do that", &why, cx),
                        }
                    }
                }
            });
        }));
    }

    fn shows_terminal(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(live), Some(worker)) = (self.live(cx), self.worker(cx)) else {
            return;
        };
        if let View::Terminal { terminal } = &view {
            let is_old = std::mem::take(&mut self.side.has_an_old_terminal);
            let open = self.side.terminal.as_ref().filter(|_| !is_old);
            let same = open.is_some_and(|open| open.read(cx).id == *terminal);
            if !same {
                let open = cx.new(|cx| Terminal::new(&live, worker, terminal.clone(), cx));
                self.side.terminal = Some(open);
            }
            let opened = !same || self.side.view.is_none();
            if opened
                && !std::mem::take(&mut self.side.quiet)
                && let Some(open) = &self.side.terminal
            {
                open.focus_handle(cx).focus(window, cx);
            }
        }
        self.side.show(Arc::new(Looked {
            is: Saw::View(Box::new(view)),
            around: Around::default(),
            from: String::new(),
            as_of: String::new(),
            page: None,
        }));
        self.tell_whats_open(window, cx);
    }

    pub fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_skills(cx);
        if self.side.thread.is_none() || self.over.is_some() || self.setup.is_some() {
            return;
        }
        let terminal = Key::Tool(TERMINAL.to_owned());
        if self.kept.panel_open && self.side.tabs.at == Some(terminal) {
            self.close_side(window, cx);
        } else {
            self.open_tool(TERMINAL, Value::Null, window, cx);
        }
    }

    pub(super) fn render_terminal(&mut self, cx: &mut Context<Self>) -> AnyElement {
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
                        shell.start_terminal(window, cx);
                    }),
                ),
            )
            .into_any_element()
    }
}
