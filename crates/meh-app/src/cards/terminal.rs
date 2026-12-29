use super::{CardEvent, OpenCard, OpenCardArgs, RenderCardCtx, watch};
use crate::{
    app_state::AppState,
    shell::Shell,
    startup_trace::shown_once_drawn,
    terminal::Terminal,
    ui::{self, Weight, sentence},
};
use gpui_kit::*;
use meh_client::load_trace::LoadTrace;
use meh_client::outbox::is_starting;
use meh_proto::{
    id::ThreadId,
    ui::{TERMINAL_PANEL, View},
};

struct TerminalView {
    thread: ThreadId,
    hub: Entity<AppState>,
    terminal: Option<Entity<Terminal>>,
    starting: Option<Task<()>>,
    trouble: Option<String>,
    quiet: bool,
    has_an_old_terminal: bool,
    needs_resume: bool,
    is_shown: bool,
}

impl EventEmitter<CardEvent> for TerminalView {}

impl TerminalView {
    fn new(
        thread: ThreadId,
        hub: Entity<AppState>,
        quiet: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&hub, window, |this, _, window, cx| {
            if this.is_shown
                && (this.terminal.is_none() || this.needs_resume)
                && this.starting.is_none()
            {
                this.start(window, cx);
            }
        })
        .detach();
        Self {
            thread,
            hub,
            terminal: None,
            starting: None,
            trouble: None,
            quiet,
            has_an_old_terminal: false,
            needs_resume: false,
            is_shown: false,
        }
    }

    fn has_started(&self, cx: &App) -> bool {
        let threads = &self.hub.read(cx).index.threads;
        !threads.get(&self.thread).is_some_and(is_starting)
    }

    fn shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_shown = true;
        if let Some(terminal) = self.terminal.clone() {
            self.needs_resume = true;
            if !self.has_an_old_terminal && !terminal.read(cx).closed && !self.quiet {
                terminal.focus_handle(cx).focus(window, cx);
            }
        }
        self.start(window, cx);
        cx.notify();
    }

    fn hidden(&mut self, cx: &mut Context<Self>) {
        self.is_shown = false;
        self.starting = None;
        self.needs_resume = false;
        if let Some(terminal) = &self.terminal {
            terminal.update(cx, |terminal, _| terminal.pause());
        }
    }

    fn reconnected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_one = self.terminal.is_some();
        self.quiet = !self
            .terminal
            .as_ref()
            .is_some_and(|open| open.focus_handle(cx).is_focused(window));
        self.has_an_old_terminal = has_one;
        if self.is_shown {
            self.needs_resume = has_one;
            self.start(window, cx);
        }
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(live) = self.hub.read(cx).live() else {
            return;
        };
        if !self.is_shown || !self.has_started(cx) {
            return;
        }
        let opening = LoadTrace::of_panel(TERMINAL_PANEL, self.terminal.is_none());
        let asked = opening.within(|| live.opens_terminal(self.thread));
        self.starting = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = asked.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.starting = None;
                cx.notify();
                match answer {
                    Ok(shown) => {
                        this.trouble = None;
                        opening.within(|| this.shows(shown.view, window, cx));
                        shown_once_drawn(opening, window, cx);
                    }
                    Err(error) => {
                        let hub = this.hub.read(cx);
                        let why = hub.why(&error);
                        opening.failed(hub.fails_as());
                        match this.terminal.is_none() {
                            true => this.trouble = Some(sentence(&why)),
                            false => cx.emit(CardEvent::Toast {
                                title: "Couldn't do that".to_owned(),
                                body: why,
                            }),
                        }
                    }
                }
            });
        }));
    }

    fn shows(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        let worker = hub
            .index
            .threads
            .get(&self.thread)
            .map(|listed| listed.worker);
        let (Some(live), Some(worker)) = (hub.live(), worker) else {
            return;
        };
        if let View::Terminal { terminal } = &view {
            let is_old = std::mem::take(&mut self.has_an_old_terminal);
            let open = self.terminal.as_ref().filter(|_| !is_old);
            let same =
                open.is_some_and(|open| open.read(cx).id == *terminal && !open.read(cx).closed);
            if same {
                if let Some(open) = &self.terminal {
                    open.update(cx, |open, cx| open.resume(&live, cx));
                }
            } else {
                let open = cx.new(|cx| Terminal::new(&live, worker, terminal.clone(), cx));
                if !self.is_shown {
                    open.update(cx, |open, _| open.pause());
                }
                self.terminal = Some(open);
            }
            self.needs_resume = false;
            if !std::mem::take(&mut self.quiet)
                && self.is_shown
                && let Some(open) = &self.terminal
            {
                open.focus_handle(cx).focus(window, cx);
            }
        }
        cx.notify();
    }

    fn render_body(&mut self, ctx: &RenderCardCtx<'_>, cx: &mut Context<Self>) -> AnyElement {
        if let Some(trouble) = ctx.gateway_trouble.or(self.trouble.as_deref()) {
            return div()
                .px(px(16.))
                .child(ui::quiet(trouble.to_owned(), cx))
                .into_any_element();
        }
        let Some(terminal) = self.terminal.clone() else {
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
                    cx.listener(|this, _, window, cx| {
                        this.terminal = None;
                        this.start(window, cx);
                    }),
                ),
            )
            .into_any_element()
    }
}

pub(crate) struct TerminalCard {
    entity: Entity<TerminalView>,
    _watching: [Subscription; 2],
}

impl TerminalCard {
    pub(crate) fn open(
        thread: ThreadId,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let entity = cx.new(|cx| TerminalView::new(thread, args.hub, args.quiet, window, cx));
        let _watching = watch(&entity, window, cx);
        Self { entity, _watching }
    }
}

impl OpenCard for TerminalCard {
    fn shown(&mut self, window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, cx| view.shown(window, cx));
    }

    fn hidden(&mut self, _window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, cx| view.hidden(cx));
    }

    fn set_quiet(&mut self, quiet: bool, cx: &mut App) {
        self.entity.update(cx, |view, _| view.quiet = quiet);
    }

    fn render(
        &mut self,
        ctx: &RenderCardCtx<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.entity.update(cx, |view, cx| view.render_body(ctx, cx))
    }

    fn reconnected(&mut self, window: &mut Window, cx: &mut App) {
        self.entity
            .update(cx, |view, cx| view.reconnected(window, cx));
    }
}
