use crate::{
    rows::{CORNER, panel},
    theme::look,
    ui::{self, Ring as _},
    ui_inspector::Named as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_link::api::permissions::{Asked, Asker, Line, Question, RequestedSkill, Source};

const COLUMN: Pixels = px(220.);
const LINES_OF_TITLE: usize = 3;
const WIDEST_TITLE: f32 = 600.;
const TITLE: Pixels = px(15.);

fn command(runs: &str, cx: &App) -> Div {
    ui::mono(runs.to_owned())
        .line_height(px(18.))
        .text_color(look(cx).quiet)
}

fn line(it: &Line, runs: Option<&str>, cx: &App) -> Div {
    let Line {
        icon,
        words,
        more,
        is_new,
        is_program,
    } = it;
    let icon = ui::icon(icon).text_color(look(cx).quiet);
    let words = div()
        .flex_1()
        .min_w_0()
        .line_height(px(20.))
        .child(words.clone())
        .children(
            more.clone()
                .map(|more| ui::quiet(more, cx).text_size(px(12.)).line_height(px(18.))),
        )
        .when(*is_program, |line| {
            line.children(runs.map(|runs| command(runs, cx)))
        });
    div()
        .flex()
        .gap(px(10.))
        .child(icon.mt(px(2.)))
        .child(words)
        .children(is_new.then(|| ui::tag("New", false, cx)))
}

fn section(title: &'static str, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(ui::quiet(title, cx).text_size(px(12.)).line_height(px(16.)))
}

fn group(title: &'static str, all: &[Line], runs: Option<&str>, cx: &App) -> Div {
    let none =
        (all.is_empty() && runs.is_none()).then(|| ui::quiet("None", cx).line_height(px(20.)));
    let separate = runs.filter(|_| !all.iter().any(|line| line.is_program));
    section(title, cx)
        .children(all.iter().map(|it| line(it, runs, cx)))
        .children(separate.map(|runs| command(runs, cx).ml(px(26.))))
        .children(none)
}

fn groups(
    brings: &[Line],
    may: &[Line],
    runs: Option<&str>,
    cx: &App,
) -> impl Iterator<Item = Div> {
    let brings = (!brings.is_empty()).then(|| group("You get", brings, None, cx));
    brings
        .into_iter()
        .chain([group("Permissions", may, runs, cx)])
}

pub fn side_by_side(brings: &[Line], may: &[Line], runs: Option<&str>, cx: &App) -> Div {
    let columns = groups(brings, may, runs, cx).map(|all| all.flex_1().min_w(COLUMN));
    panel(cx)
        .items_start()
        .gap(px(24.))
        .py(px(16.))
        .rounded(CORNER)
        .children(columns)
}

pub fn source_link(source: &Source, on_page: bool, cx: &App) -> Stateful<Div> {
    let Source {
        repository,
        detail,
        words: named,
        url,
    } = source;
    let look = look(cx);
    let name = if repository.is_empty() {
        named
    } else {
        repository
    };
    let icon = if on_page { "folder-git-2" } else { "github" };
    let address = url.clone();
    let url = url.clone();
    let words = div()
        .flex_1()
        .min_w_0()
        .line_height(px(20.))
        .child(
            div()
                .when(on_page, |name| name.font_weight(FontWeight::SEMIBOLD))
                .child(name.clone()),
        )
        .when(!detail.is_empty(), |words| {
            words
                .child(ui::quiet(detail.clone(), cx).when(!on_page, |text| text.text_size(px(12.))))
        })
        .when(!on_page && !address.is_empty(), |words| {
            let address = ui::quiet(address, cx).text_size(px(12.));
            words.child(address.line_height(px(18.)))
        });
    div()
        .id("extension-source")
        .role(Role::Link)
        .named(format!("Open {named} on GitHub"))
        .tab_index(0)
        .flex()
        .gap(px(10.))
        .when(on_page, |row| {
            row.bg(look.panel)
                .px(px(16.))
                .py(px(10.))
                .min_h(px(62.))
                .gap(px(16.))
                .items_center()
        })
        .cursor_pointer()
        .hover(|style| style.bg(look.raise_2))
        .ring(look.focus)
        .child(
            ui::icon(icon)
                .text_color(look.quiet)
                .when(!on_page, |icon| icon.mt(px(2.))),
        )
        .child(words)
        .child(
            ui::icon("external-link")
                .text_color(look.quiet)
                .when(!on_page, |icon| icon.mt(px(2.))),
        )
        .on_click(move |_, _, cx| cx.open_url(&url))
}

fn asked_by(asker: &Asker, cx: &App) -> Div {
    let Asker {
        agent,
        thread_title,
    } = asker;
    let its = Line {
        icon: "bot".to_owned(),
        words: agent.clone(),
        more: (!thread_title.is_empty()).then(|| format!("In the thread {thread_title}")),
        ..Line::default()
    };
    let its = section("Asked by", cx).child(line(&its, None, cx));
    its.flex_none().pt(px(10.)).pb(px(6.))
}

fn extension(it: &Asked, is_named: bool, cx: &App) -> Div {
    let Asked {
        name,
        brings,
        may,
        runs,
    } = it;
    let name = is_named.then(|| div().font_weight(FontWeight::SEMIBOLD).child(name.clone()));
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(18.))
        .pt(px(10.))
        .pb(px(6.))
        .children(name)
        .children(groups(brings, may, runs.as_deref(), cx))
}

fn asked_from(source: &Source, cx: &App) -> Div {
    let its = section("From", cx).child(source_link(source, false, cx));
    its.flex_none().pt(px(12.)).pb(px(20.))
}

pub fn only_skill(question: &Question) -> Option<&RequestedSkill> {
    let Question {
        title: _,
        text: _,
        is_experimental,
        button: _,
        adds_an_agent,
        extensions,
        source: _,
        asker: _,
        skills,
        automation,
    } = question;
    let has_more =
        *is_experimental || *adds_an_agent || !extensions.is_empty() || automation.is_some();
    match &skills[..] {
        [skill] if !has_more => Some(skill),
        _ => None,
    }
}

pub fn above_a_skill(question: &Question, cx: &App) -> Div {
    let Question {
        title: _,
        text,
        is_experimental: _,
        button: _,
        adds_an_agent: _,
        extensions: _,
        source,
        asker,
        skills: _,
        automation: _,
    } = question;
    let text = (!text.is_empty()).then(|| {
        ui::quiet(text.clone(), cx)
            .line_height(relative(1.5))
            .flex_none()
    });
    let asker = asker.iter().map(|it| asked_by(it, cx).py(px(0.)));
    let source = source.iter().map(|it| asked_from(it, cx).py(px(0.)));
    let columns = asker.chain(source);
    let columns = columns.map(|its| its.flex_1().min_w(COLUMN));
    let columns = div()
        .flex()
        .flex_wrap()
        .gap_x(px(24.))
        .gap_y(px(8.))
        .children(columns);
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .children(text)
        .child(columns)
}

pub struct DrawnQuestion {
    pub heading: Div,
    pub text: Option<Div>,
    pub details: Vec<AnyElement>,
    pub button: String,
}

impl DrawnQuestion {
    pub fn of(question: &Question, skills: Option<AnyElement>, window: &Window, cx: &App) -> Self {
        let Question {
            title,
            text,
            is_experimental,
            button,
            adds_an_agent,
            extensions,
            source,
            asker,
            skills: _,
            automation: _,
        } = question;
        let agent = adds_an_agent.then(|| ui::tag("Agent", false, cx));
        let experimental = is_experimental.then(|| ui::experimental(cx));
        let tags = agent.into_iter().chain(experimental);
        let is_named =
            |it: &Asked| extensions.len() > 1 || !it.name.is_empty() && !title.contains(&it.name);
        let asker = asker.iter().map(|it| asked_by(it, cx));
        let each = extensions.iter().map(|it| extension(it, is_named(it), cx));
        let source = source.iter().map(|source| asked_from(source, cx));
        let details = asker.chain(each).chain(source);
        let details = details.map(IntoElement::into_any_element);
        Self {
            details: skills.into_iter().chain(details).collect(),
            heading: heading(title).children(tags.map(|tag| tag.font_weight(FontWeight::NORMAL))),
            ..Self::plain(title, text, button, window, cx)
        }
    }

    pub fn plain(title: &str, text: &str, button: &str, window: &Window, cx: &App) -> Self {
        let width = ui::width_of(title, TITLE, FontWeight::SEMIBOLD, window);
        let whole_title = (width > WIDEST_TITLE).then(|| div().child(title.to_owned()));
        let text = (!text.is_empty()).then(|| ui::quiet(text.to_owned(), cx));
        let has_words = whole_title.is_some() || text.is_some();
        let words = div().flex().flex_col().flex_none().gap(px(8.));
        let words = words.line_height(relative(1.5));
        Self {
            heading: heading(title),
            text: has_words.then(|| words.children(whole_title).children(text)),
            details: vec![],
            button: button.to_owned(),
        }
    }
}

fn heading(title: &str) -> Div {
    let title = div()
        .min_w_0()
        .text_ellipsis()
        .line_clamp(LINES_OF_TITLE)
        .child(title.to_owned());
    div()
        .flex()
        .flex_none()
        .items_center()
        .text_size(TITLE)
        .font_weight(FontWeight::SEMIBOLD)
        .child(title)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::permissions::ICONS;
    use std::prelude::v1::test;

    #[test]
    fn it_can_draw_each_icon_of_a_line() {
        for icon in ICONS {
            assert!(ui::has_icon(icon), "{icon}");
        }
    }
}
