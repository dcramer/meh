use crate::{
    rows::CORNER,
    shell::Shell,
    theme::{MONO, look},
    ui::{self, Lit as _, Ring as _},
    ui_inspector::Named as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::notifications::{Line, Mark, Proof, Security, Text};
use meh_proto::id::ThreadId;

pub(super) const AFTER: Pixels = px(18.);
const BEFORE: Pixels = px(26.);
const SMALL: Pixels = ui::text::NOTE;
const TEXT: Pixels = px(20.);
const PLACE: Pixels = px(230.);

fn text_line(line: &Text, cx: &App) -> Div {
    let look = look(cx);
    let back = match line.mark {
        Mark::Added => Some(look.added_row),
        Mark::Removed => Some(look.removed_row),
        Mark::Same => None,
    };
    div()
        .min_h(TEXT)
        .line_height(TEXT)
        .px(px(12.))
        .font_family(MONO)
        .text_size(SMALL)
        .text_color(match back {
            Some(_) => look.text,
            None => look.code,
        })
        .when_some(back, |line, back| line.bg(back))
        .child(line.text.clone())
}

#[derive(Clone, Copy)]
struct Ends {
    is_first: bool,
    is_last: bool,
}

fn head(proof: &Proof, cx: &App) -> Div {
    let look = look(cx);
    let name = ui::mono(proof.name.clone()).text_color(look.text);
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(12.))
        .bg(look.panel)
        .child(name.flex_1().min_w_0().truncate())
        .child(
            div()
                .flex_none()
                .text_size(SMALL)
                .text_color(look.quiet)
                .child(proof.word.clone()),
        )
}

fn file(proof: &Proof, ends: Ends, cx: &App) -> Div {
    let look = look(cx);
    let has_text = !proof.text.is_empty();
    let text = has_text.then(|| {
        div()
            .py(px(6.))
            .when(ends.is_last, |text| text.rounded_b(CORNER))
            .bg(if look.dark { look.deep } else { look.panel })
            .children(proof.text.iter().map(|line| text_line(line, cx)))
    });
    let head = head(proof, cx)
        .h(px(30.))
        .when(ends.is_first, |head| head.rounded_t(CORNER))
        .when(ends.is_last && !has_text, |head| head.rounded_b(CORNER));
    div().child(head).children(text)
}

pub(super) fn render_proof(all: &[Proof], has_more: bool, cx: &App) -> Div {
    let are_places = all.iter().all(|its| its.is_a_place);
    let more = has_more.then(|| {
        div()
            .px(px(12.))
            .h(px(30.))
            .flex()
            .items_center()
            .rounded_b(CORNER)
            .bg(look(cx).panel)
            .child(ui::quiet("And more files", cx).text_size(SMALL))
    });
    let shown = all.iter().enumerate().map(|(at, its)| {
        let ends = Ends {
            is_first: at == 0,
            is_last: at + 1 == all.len() && !has_more,
        };
        if !are_places {
            return file(its, ends, cx);
        }
        let place = head(its, cx).w_full().h(px(38.)).rounded(CORNER);
        div().flex_1().min_w(PLACE).child(place)
    });
    div()
        .mt(px(4.))
        .mb(px(12.))
        .ml(BEFORE)
        .mr(AFTER)
        .flex()
        .map(|proof| match are_places {
            true => proof.flex_wrap(),
            false => proof.flex_col(),
        })
        .gap(px(2.))
        .children(shown)
        .children(more)
}

impl Shell {
    fn render_its_thread(
        &self,
        id: &str,
        thread: ThreadId,
        title: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        div()
            .id(SharedString::from(format!("thread-of-{id}")))
            .role(Role::Link)
            .named(title.to_owned())
            .tab_index(0)
            .min_w_0()
            .truncate()
            .cursor_pointer()
            .text_color(look.text)
            .hover(Styled::underline)
            .ring(look.focus)
            .child(title.to_owned())
            .on_click(cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                shell.open_notification(thread, window, cx);
            }))
    }

    pub(super) fn render_security(
        &self,
        line: &Line,
        its: &Security,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let is_unread = line.is_unread();
        let title = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_none()
                    .max_w_full()
                    .truncate()
                    .text_color(if is_unread { look.text } else { look.thread })
                    .when(is_unread, |title| title.font_weight(FontWeight::SEMIBOLD))
                    .child(line.title.clone()),
            )
            .children(its.of.clone().map(|of| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(SMALL)
                    .text_color(look.faint)
                    .child(of)
            }));
        let thread = its.thread.zip(line.within.as_deref());
        let thread = thread.map(|(id, title)| self.render_its_thread(&line.id, id, title, cx));
        let below = (its.on.is_some() || thread.is_some()).then(|| {
            div()
                .flex()
                .gap(px(6.))
                .text_size(SMALL)
                .text_color(look.quiet)
                .children(its.on.clone().map(|on| div().flex_none().child(on)))
                .children((its.on.is_some() && thread.is_some()).then_some("·"))
                .children(thread)
        });
        let ends = [its.did.clone(), Some(line.when.clone())];
        let ends: Vec<_> = ends.into_iter().flatten().collect();
        let end = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .text_size(SMALL)
            .text_color(look.quiet)
            .child(ends.join(" · "))
            .child(
                div()
                    .flex()
                    .justify_center()
                    .w(px(10.))
                    .child(ui::mark(line.state, false, &look, cx)),
            );
        let row = div()
            .id(SharedString::from(format!("security-{}", line.id)))
            .named(line.aloud());
        let row = match line.takes_a_click() {
            true => self.opens_security(row, line, cx),
            false => row.role(Role::ListItem),
        };
        row.flex()
            .items_center()
            .gap(px(10.))
            .min_h(px(if below.is_some() { 48. } else { 34. }))
            .mx(px(-9.))
            .px(px(9.))
            .rounded(ui::corner::CONTROL)
            .child(ui::icon(line.icon).flex_none().text_color(match is_unread {
                true => look.text,
                false => look.faint,
            }))
            .child(div().flex_1().min_w_0().child(title).children(below))
            .child(end)
            .into_any_element()
    }

    pub(super) fn opens_security(
        &self,
        row: Stateful<Div>,
        line: &Line,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let line = line.clone();
        row.role(Role::Button)
            .tab_index(0)
            .cursor_pointer()
            .lit(None, look.raise_2)
            .ring(look.focus)
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.open_security(&line, window, cx);
            }))
    }
}
