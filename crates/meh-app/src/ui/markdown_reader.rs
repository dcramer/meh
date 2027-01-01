use super::{dialog::scroll_bar, markdown::styled_markdown, text};
use gpui_kit::component::text::{CaretAffinity, TextView, TextViewState};
use gpui_kit::*;
use std::{cell::Cell, rc::Rc};

const BUILT_IN_SCROLL_BAR: Pixels = px(20.);

#[derive(Clone, Copy)]
enum ScrollTarget {
    Offset(ListOffset),
    Line(u32),
    RevealedLine {
        line: u32,
        start: usize,
        was_painted: bool,
    },
}

pub struct MarkdownReader {
    pub view: Entity<TextViewState>,
    target: Rc<Cell<Option<ScrollTarget>>>,
}

impl MarkdownReader {
    pub fn new(text: &str, cx: &mut App) -> Self {
        Self {
            view: cx.new(|cx| TextViewState::markdown(text, cx)),
            target: Rc::default(),
        }
    }

    pub fn set_text(&self, text: &str, cx: &mut App) {
        let target = match self.target.get() {
            Some(ScrollTarget::RevealedLine { line, .. }) => ScrollTarget::Line(line),
            Some(target) => target,
            None => {
                let list = self.view.read(cx).list_state();
                ScrollTarget::Offset(list.logical_scroll_top())
            }
        };
        self.target.set(Some(target));
        self.view.update(cx, |view, cx| view.set_text(text, cx));
    }

    pub fn is_parsing(&self, cx: &App) -> bool {
        self.view.read(cx).is_parsing()
    }

    pub fn scroll_to_top(&self, cx: &App) {
        self.target.set(None);
        let list = self.view.read(cx).list_state();
        list.scroll_to(ListOffset::default());
    }

    pub fn scroll_to_line(&self, line: u32, cx: &mut App) {
        self.target.set(Some(ScrollTarget::Line(line)));
        self.view.update(cx, |_, cx| cx.notify());
    }

    pub fn render(
        &self,
        gutter: Pixels,
        under_code: Option<Rgba>,
        cx: &App,
        follow: impl Fn(&str, &mut Window, &mut App) + Send + Sync + 'static,
    ) -> Div {
        let text = TextView::new(&self.view).scrollable(true);
        let text = styled_markdown(text, heading_size, under_code, cx, follow);
        let (view, target) = (self.view.clone(), self.target.clone());
        let scrolls = canvas(
            move |_, window, cx| {
                if view.read(cx).is_parsing() {
                    return;
                }
                match target.take() {
                    Some(ScrollTarget::Offset(offset)) => {
                        view.read(cx).list_state().scroll_to(offset);
                    }
                    Some(ScrollTarget::Line(line)) => {
                        let target = target.clone();
                        window.defer(cx, move |_, cx| {
                            view.update(cx, |view, cx| {
                                let start = reveal_line(view, line, cx);
                                target.set(start.map(|start| ScrollTarget::RevealedLine {
                                    line,
                                    start,
                                    was_painted: false,
                                }));
                            });
                        });
                    }
                    Some(ScrollTarget::RevealedLine {
                        line,
                        start,
                        was_painted: false,
                    }) => {
                        target.set(Some(ScrollTarget::RevealedLine {
                            line,
                            start,
                            was_painted: true,
                        }));
                        window.request_animation_frame();
                    }
                    Some(ScrollTarget::RevealedLine { start, .. }) => {
                        window.defer(cx, move |_, cx| {
                            view.update(cx, |view, cx| align_to_top(view, start, cx));
                        });
                    }
                    None => {}
                }
            },
            |_, (), _, _| {},
        );
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(scrolls.absolute().size_0())
            .child(text.pr(gutter))
    }

    pub fn render_in_dialog(
        &self,
        gutter: Pixels,
        under_code: Option<Rgba>,
        cx: &App,
        follow: impl Fn(&str, &mut Window, &mut App) + Send + Sync + 'static,
    ) -> Div {
        let text = self.render(gutter + BUILT_IN_SCROLL_BAR, under_code, cx, follow);
        let text = div()
            .absolute()
            .inset_0()
            .right(-BUILT_IN_SCROLL_BAR)
            .flex()
            .flex_col()
            .child(text);
        let bar = scroll_bar(self.view.read(cx).list_state()).viewport_from_layout();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(text)
            .child(div().absolute().inset_0().child(bar))
    }
}

fn reveal_line(
    view: &mut TextViewState,
    line: u32,
    cx: &mut Context<TextViewState>,
) -> Option<usize> {
    view.list_state().scroll_to_end();
    cx.notify();
    let text = view.rendered_text();
    let source = text.source();
    let lines_above = line.saturating_sub(1) as usize;
    let above = source.split_inclusive('\n').take(lines_above);
    let start = above.map(str::len).sum();
    let shown = text.range_for_source(start..source.len())?;
    view.reveal_range(shown.start..shown.start, cx).ok()?;
    view.set_hit_testable(true, cx);
    Some(start)
}

fn align_to_top(view: &mut TextViewState, start: usize, cx: &mut Context<TextViewState>) {
    let painted = view.bounds_for_source_offset(start, CaretAffinity::Downstream);
    if let Some(painted) = painted {
        let list = view.list_state();
        list.scroll_by(painted.top() - list.viewport_bounds().top());
    }
    view.set_hit_testable(false, cx);
    cx.notify();
}

fn heading_size(level: u8) -> Pixels {
    match level {
        1 => px(18.),
        2 => px(16.),
        _ => text::CONTROL,
    }
}
