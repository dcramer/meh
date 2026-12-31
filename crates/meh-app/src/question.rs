use crate::{
    theme::look,
    ui::{
        self, Ring as _,
        dialog::{self, BadgeTone},
        rows::{CORNER, panel},
    },
    ui_inspector::Named as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_link::api::permissions::{
    Asked, Asker, Line, Question, QuestionTone, RequestedSkill, Source,
};

const COLUMN: Pixels = px(220.);
const LINES_OF_TITLE: usize = 3;
const WIDEST_TITLE: f32 = 600.;
const TITLE: Pixels = ui::text::DIALOG_TITLE;

pub fn caution_banner(words: &str, tone: BadgeTone, cx: &App) -> Div {
    let look = look(cx);
    let accent = match tone {
        BadgeTone::Danger => look.failed,
        BadgeTone::Plain | BadgeTone::Caution => look.needs_you,
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .px(px(11.))
        .py(px(8.))
        .rounded(ui::corner::CARD)
        .bg(look.ink.blend(accent.opacity(0.11)))
        .text_size(ui::text::NOTE)
        .line_height(px(18.))
        .text_color(look.text)
        .child(
            ui::icon(meh_client::icons::WARNING)
                .size(px(14.))
                .text_color(accent),
        )
        .child(div().flex_1().min_w_0().child(words.to_owned()))
}

pub fn provenance_strip(asker: &Asker, cx: &App) -> Div {
    let look = look(cx);
    let Asker {
        agent,
        thread_title,
    } = asker;
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(7.))
        .px(px(9.))
        .py(px(5.))
        .rounded(ui::corner::CONTROL)
        .bg(look.ink)
        .text_size(ui::text::NOTE)
        .text_color(look.quiet)
        .child(ui::icon("bot").size(px(14.)).text_color(look.quiet))
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::MEDIUM)
                .text_color(look.text)
                .child(agent.clone()),
        )
        .when(!thread_title.is_empty(), |strip| {
            strip
                .child(div().flex_none().opacity(0.45).child("·"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(thread_title.clone()),
                )
        })
}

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
        is_mono,
    } = it;
    let icon = ui::icon(icon).text_color(look(cx).quiet);
    let primary = if *is_mono {
        ui::mono(words.clone())
            .line_height(px(18.))
            .text_color(look(cx).text)
    } else {
        div().child(words.clone())
    };
    let words = div()
        .flex_1()
        .min_w_0()
        .line_height(px(20.))
        .child(primary)
        .children(more.clone().map(|more| {
            ui::quiet(more, cx)
                .text_size(ui::text::NOTE)
                .line_height(px(18.))
        }))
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

fn card_row(it: &Line, runs: Option<&str>, has_top_border: bool, cx: &App) -> Div {
    let look = look(cx);
    let Line {
        icon,
        words,
        more,
        is_new,
        is_program,
        is_mono,
    } = it;
    let well = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.))
        .mt(px(1.))
        .rounded(ui::corner::CONTROL)
        .bg(look.raise)
        .child(ui::icon(icon).size(px(14.)).text_color(look.quiet));
    let primary = if *is_mono {
        ui::mono(words.clone())
            .line_height(px(18.))
            .text_color(look.text)
    } else {
        div()
            .text_size(ui::text::LABEL)
            .font_weight(FontWeight::MEDIUM)
            .line_height(px(18.))
            .text_color(look.text)
            .child(words.clone())
    };
    let text = div()
        .flex_1()
        .min_w_0()
        .child(primary)
        .children(more.clone().map(|more| {
            ui::quiet(more, cx)
                .text_size(ui::text::NOTE)
                .line_height(px(17.))
                .mt(px(1.))
        }))
        .when(*is_program, |row| {
            row.children(runs.map(|runs| command(runs, cx)))
        });
    div()
        .flex()
        .items_start()
        .gap(px(10.))
        .px(px(12.))
        .py(px(10.))
        .when(has_top_border, |row| {
            row.border_t_1().border_color(look.line)
        })
        .child(well)
        .child(text)
        .children(is_new.then(|| ui::tag("New", false, cx)))
}

pub fn inset_card(all: &[Line], runs: Option<&str>, cx: &App) -> Div {
    let look = look(cx);
    let separate = runs.filter(|_| !all.iter().any(|line| line.is_program));
    div()
        .flex()
        .flex_col()
        .flex_none()
        .rounded(ui::corner::CARD)
        .bg(look.ink)
        .overflow_hidden()
        .children(
            all.iter()
                .enumerate()
                .map(|(at, it)| card_row(it, runs, at > 0, cx)),
        )
        .children(separate.map(|runs| {
            div()
                .px(px(12.))
                .py(px(8.))
                .when(!all.is_empty(), |row| {
                    row.border_t_1().border_color(look.line)
                })
                .child(command(runs, cx))
        }))
}

fn section(title: &'static str, cx: &App) -> Div {
    div().flex().flex_col().gap(px(8.)).child(
        ui::quiet(title, cx)
            .text_size(ui::text::NOTE)
            .line_height(px(16.)),
    )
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
    let brings = (!brings.is_empty()).then(|| group("Includes", brings, None, cx));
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
            words.child(
                ui::quiet(detail.clone(), cx).when(!on_page, |text| text.text_size(ui::text::NOTE)),
            )
        })
        .when(!on_page && !address.is_empty(), |words| {
            let address = ui::quiet(address, cx).text_size(ui::text::NOTE);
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

fn extension(it: &Asked, is_named: bool, cx: &App) -> Div {
    let Asked {
        name,
        brings,
        may,
        runs,
    } = it;
    let name = is_named.then(|| div().font_weight(FontWeight::SEMIBOLD).child(name.clone()));
    if brings.is_empty() && runs.is_none() && !may.is_empty() {
        return div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.))
            .children(name)
            .child(inset_card(may, None, cx));
    }
    let brings_section =
        (!brings.is_empty()).then(|| section("Includes", cx).child(inset_card(brings, None, cx)));
    let may_section = (!may.is_empty() || runs.is_some())
        .then(|| section("Permissions", cx).child(inset_card(may, runs.as_deref(), cx)));
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(12.))
        .children(name)
        .children(brings_section)
        .children(may_section)
}

fn asked_from(source: &Source, cx: &App) -> Div {
    let its = section("From", cx).child(source_link(source, false, cx));
    its.flex_none().pt(px(4.))
}

pub fn only_skill(question: &Question) -> Option<&RequestedSkill> {
    let Question {
        title: _,
        text: _,
        caution: _,
        tone: _,
        badge_icon: _,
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
        caution,
        tone,
        badge_icon: _,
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
    let banner_tone = match tone {
        Some(QuestionTone::Danger) => BadgeTone::Danger,
        Some(QuestionTone::Plain) => BadgeTone::Plain,
        Some(QuestionTone::Caution) | None => BadgeTone::Caution,
    };
    let caution = caution
        .as_deref()
        .map(|words| caution_banner(words, banner_tone, cx));
    let asker = asker.iter().map(|it| provenance_strip(it, cx));
    let source = source.iter().map(|it| asked_from(it, cx).py(px(0.)));
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .children(text)
        .children(asker)
        .children(caution)
        .children(source)
}

pub struct DrawnQuestion {
    pub heading: Div,
    pub text: Option<Div>,
    pub provenance: Option<Div>,
    pub caution: Option<Div>,
    pub details: Vec<AnyElement>,
    pub button: String,
    pub badge: Option<(String, BadgeTone)>,
    pub is_danger: bool,
}

impl DrawnQuestion {
    pub fn of(question: &Question, skills: Option<AnyElement>, window: &Window, cx: &App) -> Self {
        let Question {
            title,
            text,
            caution,
            tone,
            badge_icon,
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
        let each = extensions.iter().map(|it| extension(it, is_named(it), cx));
        let source = source.iter().map(|source| asked_from(source, cx));
        let details = each.chain(source).map(IntoElement::into_any_element);
        let badge_tone = match tone {
            Some(QuestionTone::Plain) => BadgeTone::Plain,
            Some(QuestionTone::Caution) => BadgeTone::Caution,
            Some(QuestionTone::Danger) => BadgeTone::Danger,
            None if caution.is_some() => BadgeTone::Caution,
            None => BadgeTone::Plain,
        };
        let fallback_icon = if caution.is_some() || badge_tone == BadgeTone::Danger {
            "shield-alert"
        } else {
            meh_client::icons::CONNECTOR
        };
        let badge = if let Some(icon) = badge_icon.as_deref() {
            let chosen = if ui::has_icon(icon) {
                icon
            } else if icon == "trash-2" && ui::has_icon("trash") {
                "trash"
            } else {
                fallback_icon
            };
            Some((chosen.to_owned(), badge_tone))
        } else if caution.is_some() || tone.is_some() {
            Some((fallback_icon.to_owned(), badge_tone))
        } else if !extensions.is_empty() {
            Some((meh_client::icons::CONNECTOR.to_owned(), badge_tone))
        } else {
            None
        };
        Self {
            provenance: asker.as_ref().map(|it| provenance_strip(it, cx)),
            caution: caution
                .as_deref()
                .map(|words| caution_banner(words, badge_tone, cx)),
            details: skills.into_iter().chain(details).collect(),
            heading: heading(title).children(tags.map(|tag| tag.font_weight(FontWeight::NORMAL))),
            badge,
            is_danger: badge_tone == BadgeTone::Danger,
            ..Self::plain(title, text, button, window, cx)
        }
    }

    pub fn plain(title: &str, text: &str, button: &str, window: &Window, cx: &App) -> Self {
        let width = ui::width_of(title, TITLE, FontWeight::SEMIBOLD, window);
        let whole_title = (width > WIDEST_TITLE).then(|| div().child(title.to_owned()));
        let text = (!text.is_empty()).then(|| dialog::subtitle(text.to_owned(), cx));
        let has_words = whole_title.is_some() || text.is_some();
        let words = div().flex().flex_col().flex_none().gap(px(4.));
        let words = words.line_height(px(19.));
        Self {
            heading: heading(title),
            text: has_words.then(|| words.children(whole_title).children(text)),
            provenance: None,
            caution: None,
            details: vec![],
            button: button.to_owned(),
            badge: None,
            is_danger: false,
        }
    }
}

fn heading(title: &str) -> Div {
    let title = div()
        .min_w_0()
        .text_ellipsis()
        .line_clamp(LINES_OF_TITLE)
        .child(title.to_owned());
    dialog::title(title)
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
        for icon in [
            "shield-alert",
            "plug",
            "key-round",
            "trash",
            "triangle-alert",
        ] {
            assert!(ui::has_icon(icon), "{icon}");
        }
    }

    #[test]
    fn question_tone_and_badge_icon_stay_on_format_4_and_roundtrip() {
        let q = Question {
            title: "Unpublish artifact".into(),
            text: "Takes the public page offline.".into(),
            caution: Some("Links return 404.".into()),
            tone: Some(QuestionTone::Danger),
            badge_icon: Some("trash".into()),
            button: "Unpublish".into(),
            ..Question::default()
        };
        assert_eq!(q.format(), meh_link::api::permissions::FORMAT);
        let wire = serde_json::to_string(&q).unwrap();
        let parsed: Question = serde_json::from_str(&wire).unwrap();
        assert_eq!(parsed, q);
    }
}
