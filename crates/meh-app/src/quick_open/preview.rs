use super::shortcut;
use crate::{
    shell::Shell,
    theme::{AppTheme, MONO, look},
    ui,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    search::{Looking, Near, Preview, Quoted, preview},
    sidebar::Place,
};

const LEAST_FOR_BOTH: Pixels = px(800.);
const LIST: Pixels = px(360.);
const NAMES: Pixels = px(76.);
const LINES_OF_ONE: usize = 3;

pub fn has_room_beside(window: Pixels) -> bool {
    window >= LEAST_FOR_BOTH
}

pub fn render_said_in_a_row(said: &Quoted, look: &AppTheme) -> Div {
    let who = match said.by.as_str() {
        "You" => "You: ",
        _ => "",
    };
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_color(look.quiet)
        .text_size(ui::text::NOTE)
        .line_height(relative(1.4))
        .children(said.icon.map(|name| did(name, look)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(render_line(said, who, look)),
        )
}

fn did(icon: &str, look: &AppTheme) -> Svg {
    ui::icon(icon).size(px(12.)).text_color(look.quiet)
}

fn render_line(said: &Quoted, before: &str, look: &AppTheme) -> Div {
    let marked = HighlightStyle {
        color: Some(look.text.into()),
        font_weight: Some(FontWeight::MEDIUM),
        ..HighlightStyle::default()
    };
    let skipped = before.len();
    let found = said.found.iter();
    let found = found.map(|at| (at.start + skipped..at.end + skipped, marked));
    let line = StyledText::new(format!("{before}{}", said.line)).with_highlights(found);
    div()
        .when(said.icon.is_some(), |line| line.font_family(MONO))
        .child(line)
}

impl Shell {
    pub fn render_beside_preview(
        &self,
        list: Div,
        place: Place,
        height: Pixels,
        cx: &Context<Self>,
    ) -> Div {
        let index = &self.hub.read(cx).index;
        let nothing = Looking::default();
        let looking = self.looking().map_or(&nothing, |search| &search.looking);
        let mut about = preview(index, place, looking, meh_client::now_ms());
        let keys = shortcut(place).map(|keys| ("Shortcut", keys));
        about.facts.extend(keys);
        let connected = !self.is_disconnected(cx);
        div()
            .flex()
            .gap(px(5.))
            .h(height)
            .child(list.flex_none().w(LIST))
            .child(render_preview(about, connected, cx))
    }
}

fn render_preview(about: Preview, connected: bool, cx: &App) -> Div {
    let look = look(cx);
    let title = div()
        .flex_none()
        .text_size(ui::text::BODY)
        .line_height(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .line_clamp(2)
        .child(about.title);
    let says = (!about.says.is_empty()).then(|| ui::quiet(about.says, cx).flex_none());
    let facts = about.facts.into_iter().map(|(name, value)| {
        let value = div().flex_1().min_w_0().truncate().child(value);
        fact(name, &look).child(value)
    });
    let left = about.left.into_iter().map(|(window, left, is_old)| {
        fact(window, &look)
            .child(ui::meter(left, 120., is_old, &look))
            .child(note(format!("{left:.0}% left"), &look))
    });
    let working_count = if connected {
        about
            .near
            .iter()
            .filter(|near| {
                near.icon.is_none() && near.mark == Some(meh_proto::thread::State::Working)
            })
            .count()
    } else {
        0
    };
    let mut working_at = 0;
    let near = about.near.into_iter().map(|near| {
        let turn = (connected
            && near.icon.is_none()
            && near.mark == Some(meh_proto::thread::State::Working))
        .then(|| {
            let index = working_at;
            working_at += 1;
            (index, working_count)
        });
        render_near(near, connected, turn, &look, cx)
    });
    let near = part(near, px(6.)).map(|near| match about.near_is {
        "" => near,
        name => div()
            .child(ui::label(name, cx).pb(px(6.)))
            .child(near)
            .flex_none(),
    });
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(12.))
        .overflow_hidden()
        .px(px(16.))
        .py(px(14.))
        .rounded(ui::corner::CONTROL)
        .bg(look.panel)
        .text_size(ui::text::NOTE)
        .line_height(px(18.))
        .child(title)
        .children(says)
        .children(part(facts.chain(left), px(4.)))
        .children(about.said.iter().map(|said| render_said(said, &look)))
        .children(near)
}

fn part(rows: impl Iterator<Item = Div>, gap: Pixels) -> Option<Div> {
    let mut rows = rows.peekable();
    rows.peek()?;
    let part = div().flex().flex_none().flex_col().gap(gap);
    Some(part.children(rows))
}

fn note(words: impl Into<SharedString>, look: &AppTheme) -> Div {
    let words = div().text_color(look.quiet).child(words.into());
    words.flex_none()
}

fn fact(name: impl Into<SharedString>, look: &AppTheme) -> Div {
    let name = note(name, look).w(NAMES);
    div().flex().items_center().gap(px(8.)).child(name)
}

fn render_said(said: &Quoted, look: &AppTheme) -> Div {
    let head = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .children(said.icon.map(|name| did(name, look)))
        .child(note(said.by.clone(), look))
        .child(div().flex_1())
        .child(note(said.age.clone(), look));
    let size = if said.icon.is_some() {
        px(12.)
    } else {
        ui::text::CONTROL
    };
    let line = render_line(said, "", look)
        .text_color(look.quiet)
        .text_size(size)
        .line_height(px(20.))
        .text_ellipsis()
        .line_clamp(LINES_OF_ONE);
    div().flex_none().child(head).child(line)
}

fn render_near(
    near: Near,
    connected: bool,
    turn: Option<(usize, usize)>,
    look: &AppTheme,
    cx: &App,
) -> Div {
    let icon = near.icon.map(|name| {
        let icon = ui::icon(name).size(px(15.)).text_color(look.quiet);
        icon.into_any_element()
    });
    let mark = near.mark;
    let mark = mark.map(|state| ui::mark_in_turn(state, connected, turn, look, cx));
    let lead = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(18.))
        .children(icon.or(mark));
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(lead)
        .child(div().flex_1().min_w_0().truncate().child(near.name))
        .child(note(near.detail, look))
}
