use super::{PanelView, PanelViewHost};
use crate::{
    cards::{CardEvent, RenderCardCtx},
    panel::{
        AROUND,
        overview::{self, BESIDE_A_ROW},
        prompts::{self, Typed},
        view,
    },
    theme::{AppTheme, look},
    ui::{self, Ring as _},
    ui_inspector::{self, Named as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{filter_threshold::is_many, formatting, views::what_opens};
use meh_proto::{
    pr::{Size as PrSize, display::PrDisplay},
    ui::{CheckRow, Gate, PrGroup, PullRequestView, Said, Standing},
};

const FIND: &str = "Find a pull request";
const MARK: f32 = 14.;
const NAME: f32 = 56.;
const LINES_OF_ONE: usize = 8;
const LETTERS_OF_ONE: usize = 480;
const TALLEST_OF_ONE: f32 = 168.;

fn mark(stands: Standing, look: &AppTheme) -> Div {
    let (name, size, colour) = match stands {
        Standing::Passed => ("check", px(MARK), look.quiet),
        Standing::Failed => ("x", px(MARK), look.failed),
        Standing::Running => ("ring", ui::MARK, look.ring),
        Standing::Waits => ("ring-later", ui::MARK, look.ring),
        Standing::Nothing => ("minus", px(MARK), look.faint),
    };
    let icon = ui::icon(name).size(size).text_color(colour);
    let place = div().flex().flex_none().items_center().justify_center();
    place.w(px(MARK)).child(icon)
}

fn row(id: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(10.))
        .min_h(px(32.))
        .px(px(8.))
        .rounded(px(6.))
        .text_size(ui::CONTROL)
}

fn clickable(row: Stateful<Div>, name: String, look: &AppTheme) -> Stateful<Div> {
    row.role(Role::Button)
        .named(name)
        .tab_index(0)
        .cursor_pointer()
        .hover(|style| style.bg(look.raise_2))
        .ring(look.focus)
}

fn arrow(is_open: bool, look: &AppTheme) -> Svg {
    let name = match is_open {
        true => "chevron-down",
        false => "chevron-right",
    };
    ui::icon(name).size(px(12.)).text_color(look.faint)
}

fn is_long(body: &str) -> bool {
    body.lines().count() > LINES_OF_ONE || body.chars().count() > LETTERS_OF_ONE
}

impl PanelView {
    pub(super) fn render_pull_request_view(
        &mut self,
        its: &PullRequestView,
        ctx: &RenderCardCtx<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let comments = (!its.comments.is_empty()).then(|| {
            let each: Vec<_> = its
                .comments
                .iter()
                .map(|said| self.render_said(said, entity.clone(), ctx, cx))
                .collect();
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(ui::label("Comments", cx))
                .children(each)
        });
        let trouble = its.trouble.clone();
        let what_it_is = self.render_what_it_is(its, ctx, cx);
        let gates = self.render_gates(its, entity.clone(), ctx, cx);
        let above = ui::vertical_scroll(
            "tool",
            &self.scroll,
            div()
                .px(px(AROUND))
                .pb(px(16.))
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(what_it_is)
                .children(trouble.map(|trouble| ui::text(trouble, cx)))
                .child(gates)
                .children(comments),
        )
        .flex_1();
        let field = its.to_comment.as_ref().map(|action| {
            let typed = Typed::sent_from_inside(&format!("Comment on #{}", its.is.number), action);
            let field = {
                let mut host =
                    PanelViewHost::new(self, entity.clone(), ctx.holes.clone(), ctx.spots.clone());
                prompts::render_typed(&mut host, typed, "pull-request", window, cx)
            };
            div().flex_none().px(px(AROUND)).pb(px(12.)).child(field)
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(above)
            .children(field)
            .into_any_element()
    }

    pub(super) fn render_pull_requests_view(
        &mut self,
        groups: &[PrGroup],
        ctx: &RenderCardCtx<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let entity = cx.entity();
        let count = groups.iter().map(|group| group.rows.len()).sum();
        let field = is_many(count).then(|| {
            let mut host =
                PanelViewHost::new(self, entity.clone(), ctx.holes.clone(), ctx.spots.clone());
            view::find_field(&mut host, "pull-requests", FIND, window, cx)
        });
        let words = field
            .as_ref()
            .map(|field| field.read(cx).value())
            .unwrap_or_default();
        let is_finding = !words.trim().is_empty();
        let mut found = 0;
        let mut parts = vec![];
        for (at, group) in groups.iter().enumerate() {
            let rows = group
                .rows
                .iter()
                .map(|row| (PrDisplay::from(&row.is), &row.open));
            let rows: Vec<_> = rows.filter(|(pr, _)| pr.is_called(&words)).collect();
            if rows.is_empty() {
                continue;
            }
            found += rows.len();
            let key = format!("pull-requests-{at}");
            let is_open = is_finding || self.is_unfolded(&key, !group.is_folded);
            let head = row(key.clone())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(group.name.clone()),
                )
                .text_size(px(12.))
                .text_color(look.quiet)
                .children((!is_finding).then(|| arrow(is_open, &look)));
            let head = match is_finding {
                true => head,
                false => clickable(head, group.name.clone(), &look)
                    .aria_expanded(is_open)
                    .on_click(self.unfolds(key, cx)),
            };
            let rows: Vec<_> = rows
                .into_iter()
                .filter(|_| is_open)
                .map(|(pr, open)| {
                    let open = open.clone();
                    let row = overview::render_pull_request_row(&pr, ctx.holes, cx);
                    row.on_click(cx.listener(move |this, _, window, cx| {
                        this.show_tool(open.clone(), window, cx);
                    }))
                })
                .collect();
            parts.push(div().flex().flex_col().child(head).children(rows));
        }
        let field = field.map(|field| {
            let input = ui::input(&field).cleanable().aria_label(FIND);
            ui_inspector::field(FIND.to_owned(), input)
        });
        ui::vertical_scroll(
            "tool",
            &self.scroll,
            div()
                .px(px(AROUND - BESIDE_A_ROW))
                .pb(px(20.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .children(field.map(|field| div().px(px(BESIDE_A_ROW)).child(field)))
                .children(parts)
                .when(found == 0, |list| {
                    list.child(ui::quiet("Nothing matches.", cx).px(px(BESIDE_A_ROW)))
                }),
        )
        .size_full()
        .into_any_element()
    }

    fn render_what_it_is(
        &self,
        its: &PullRequestView,
        ctx: &RenderCardCtx<'_>,
        cx: &mut Context<Self>,
    ) -> Div {
        let look = look(cx);
        let drawn = PrDisplay::from(&its.is);
        let url = drawn.url.clone();
        let on_github = ui::icon_button(
            "on-github",
            "square-arrow-out-up-right",
            "Open on GitHub",
            ctx.holes,
            cx,
        )
        .mt(px(-3.))
        .mr(px(-6.))
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(CardEvent::OpenLink(url.clone()))));
        let about = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(20.))
            .text_size(px(12.))
            .text_color(look.quiet)
            .child(format!("#{}", drawn.number))
            .children(its.size.map(|size| self.render_size(size, ctx.holes, cx)));
        let title = div()
            .text_size(px(15.))
            .line_height(px(20.))
            .font_weight(FontWeight::SEMIBOLD)
            .line_clamp(3)
            .child(its.title.clone());
        div()
            .flex()
            .items_start()
            .gap(px(10.))
            .pt(px(4.))
            .child(
                div()
                    .id("how-it-is")
                    .flex_none()
                    .mt(px(2.))
                    .tooltip(ui::tip(drawn.says.clone(), ctx.holes))
                    .child(ui::pr(drawn.icon, drawn.tone, &look)),
            )
            .child(div().flex_1().min_w_0().child(title).child(about))
            .child(div().flex().flex_none().child(on_github))
    }

    fn render_size(
        &self,
        size: PrSize,
        holes: &ui::Holes,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let words = div()
            .id("size")
            .flex()
            .items_center()
            .gap(px(8.))
            .child(overview::added_and_removed(
                (size.added, size.removed),
                &look,
            ))
            .child(formatting::count(size.files, "file"));
        if what_opens(&self.hub.read(cx).index, "change").is_none() {
            return words;
        }
        words
            .role(Role::Button)
            .named("Changes")
            .tab_index(0)
            .cursor_pointer()
            .rounded(px(4.))
            .hover(|style| style.text_color(look.text))
            .ring(look.focus)
            .tooltip(ui::tip("Changes", holes))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(CardEvent::OpenChanges(String::new()))))
    }

    fn render_gates(
        &mut self,
        its: &PullRequestView,
        entity: Entity<PanelView>,
        ctx: &RenderCardCtx<'_>,
        cx: &mut Context<Self>,
    ) -> Div {
        let gates: Vec<_> = its
            .gates
            .iter()
            .map(|gate| self.render_gate(gate, cx))
            .collect();
        let buttons: Vec<_> = {
            let host = PanelViewHost::new(self, entity, ctx.holes.clone(), ctx.spots.clone());
            its.buttons
                .iter()
                .enumerate()
                .map(|(at, button)| {
                    let key = format!("pull-request.{at}");
                    view::render_view_button(&host, button, key, cx).into_any_element()
                })
                .collect()
        };
        let next = (!buttons.is_empty() || !its.note.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .pt(px(8.))
                .pb(px(6.))
                .children(buttons)
                .when(!its.note.is_empty(), |next| {
                    next.child(ui::quiet(its.note.clone(), cx))
                })
        });
        div()
            .flex()
            .flex_col()
            .p(px(6.))
            .rounded(px(8.))
            .bg(if self.in_tab {
                look(cx).raise
            } else {
                look(cx).ink
            })
            .children(gates)
            .children(next)
    }

    fn is_unfolded(&self, key: &str, at_first: bool) -> bool {
        self.turned.contains(key) != at_first
    }

    fn unfolds(
        &self,
        key: String,
        cx: &mut Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _, _, cx| {
            if !this.turned.remove(&key) {
                this.turned.insert(key.clone());
            }
            cx.notify();
        })
    }

    fn render_gate(&self, gate: &Gate, cx: &mut Context<Self>) -> Div {
        let look = look(cx);
        let key = format!("gate-{}-{}", gate.name, gate.is_open);
        let folds = !gate.first.is_empty() || !gate.rest.is_empty();
        let is_open = folds && self.is_unfolded(&key, gate.is_open);
        let says = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(look.quiet)
            .child(gate.says.clone());
        let head = row(key.clone())
            .child(mark(gate.stands, &look))
            .child(
                div()
                    .flex_none()
                    .min_w(px(NAME))
                    .font_weight(FontWeight::MEDIUM)
                    .child(gate.name.clone()),
            )
            .child(says)
            .children(folds.then(|| arrow(is_open, &look)));
        let head = match folds {
            true => clickable(head, format!("{}, {}", gate.name, gate.says), &look)
                .aria_expanded(is_open)
                .on_click(self.unfolds(key, cx)),
            false => head,
        };
        let inside = is_open.then(|| self.render_checks(gate, cx));
        div().child(head).children(inside)
    }

    fn render_checks(&self, gate: &Gate, cx: &mut Context<Self>) -> Div {
        let look = look(cx);
        let inside = div().flex().flex_col().pl(px(MARK + 10.)).pb(px(4.));
        let each = |rows: &[CheckRow], of: &str, cx: &mut Context<Self>| -> Vec<_> {
            let rows = rows.iter().enumerate();
            rows.map(|(at, check)| self.render_check(check, format!("{of}-{at}"), cx))
                .collect()
        };
        let first = each(&gate.first, "check", cx);
        if first.is_empty() {
            return inside.children(each(&gate.rest, "rest", cx));
        }
        let rest = (!gate.rest.is_empty()).then(|| {
            let key = format!("rest-{}", gate.name);
            let is_open = self.is_unfolded(&key, false);
            let words = div().flex_1().min_w_0().truncate().text_color(look.quiet);
            let passed = gate.rest.iter().any(|it| it.stands == Standing::Passed);
            let stands = match passed {
                true => Standing::Passed,
                false => Standing::Nothing,
            };
            let head = row(key.clone())
                .min_h(px(28.))
                .child(mark(stands, &look))
                .child(words.child(gate.rest_says.clone()))
                .child(arrow(is_open, &look));
            let head = clickable(head, gate.rest_says.clone(), &look)
                .aria_expanded(is_open)
                .on_click(self.unfolds(key, cx));
            let rows = is_open.then(|| each(&gate.rest, "rest", cx));
            div().child(head).children(rows.into_iter().flatten())
        });
        inside.children(first).children(rest)
    }

    fn render_check(&self, check: &CheckRow, id: String, cx: &mut Context<Self>) -> Stateful<Div> {
        let look = look(cx);
        let took = check
            .took_ms
            .filter(|ms| *ms >= 1000)
            .map(formatting::spent);
        let row = row(id)
            .min_h(px(28.))
            .child(mark(check.stands, &look))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(check.name.clone()),
            )
            .children(took.map(|took| {
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(look.faint)
                    .child(took)
            }));
        let Some(url) = check.url.clone() else {
            return row;
        };
        clickable(row, check.name.clone(), &look)
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(CardEvent::OpenLink(url.clone()))))
    }

    fn render_said(
        &mut self,
        said: &Said,
        entity: Entity<PanelView>,
        ctx: &RenderCardCtx<'_>,
        cx: &mut Context<Self>,
    ) -> Div {
        let look = look(cx);
        let key = format!("said-{}", said.id);
        let fix = said.fix.as_ref().map(|button| {
            let host =
                PanelViewHost::new(self, entity.clone(), ctx.holes.clone(), ctx.spots.clone());
            view::render_view_button(&host, button, key.clone(), cx)
                .h(px(24.))
                .px(px(9.))
                .text_size(px(12.))
                .tooltip(ui::tip("Ask the agent to fix this", ctx.holes))
        });
        let about = div()
            .id(SharedString::from(format!("about-{key}")))
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis_start()
            .text_size(px(12.))
            .text_color(look.quiet)
            .child(said.about.clone())
            .when(!said.about.is_empty(), |about| {
                about.tooltip(ui::tip(said.about.clone(), ctx.holes))
            });
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_h(px(24.))
            .text_size(ui::CONTROL)
            .child(
                div()
                    .flex_none()
                    .max_w(relative(0.5))
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(said.author.clone()),
            )
            .child(about)
            .children(fix);
        let is_long = is_long(&said.body);
        let is_whole = !is_long || self.is_unfolded(&key, false);
        let link_entity = entity.downgrade();
        let body = div()
            .when(!is_whole, |body| {
                body.max_h(px(TALLEST_OF_ONE)).overflow_hidden()
            })
            .child(view::markdown_with(
                &said.body,
                &key,
                move |url, _, cx| {
                    let _ = link_entity.update(cx, |_, cx| {
                        cx.emit(CardEvent::OpenLink(url.to_owned()));
                    });
                },
                cx,
            ));
        let more = is_long.then(|| {
            let words = if is_whole { "Show less" } else { "Show all" };
            let id = SharedString::from(format!("more-{key}"));
            ui::button(id, words, ui::Weight::Quiet, cx)
                .text_color(look.quiet)
                .on_click(self.unfolds(key, cx))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(head)
            .child(body)
            .children(more.map(|more| {
                use ui::Hangs as _;
                div().flex().child(more.hangs_left())
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_long_comment_is_one_with_many_lines_or_letters() {
        assert!(!is_long("Bound it?"));
        assert!(!is_long(&"a\n".repeat(LINES_OF_ONE)));
        assert!(is_long(&"a\n".repeat(LINES_OF_ONE + 1)));
        assert!(is_long(&"a".repeat(LETTERS_OF_ONE + 1)));
    }
}
