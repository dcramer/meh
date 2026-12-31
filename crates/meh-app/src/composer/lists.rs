use crate::{theme::look, ui};
use gpui_kit::{
    component::input::{InlineToken, InlineTokenContext, InputContent, TextareaState},
    *,
};
use meh_client::compose::{self, MarkerKind};
use std::ops::Range;

const BULLET_ID: &str = "bullet";
const ORDERED_PREFIX: &str = "ordered:";
const TASK_OPEN_ID: &str = "task:open";
const TASK_DONE_ID: &str = "task:done";
const MENTION_PREFIX: &str = "artifact:";

pub fn content(text: String) -> InputContent {
    build_content(&text, &[])
}

pub fn sync(field: &mut TextareaState, cx: &mut Context<TextareaState>) {
    let text = field.value();
    let selections = field.selections();
    let _ = field.set_tokens(build_content(&text, &selections), cx);
}

pub fn render(token: &InlineTokenContext, _window: &mut Window, cx: &mut App) -> AnyElement {
    let look = look(cx);
    let color = if token.is_selected() {
        look.text
    } else {
        look.quiet
    };
    let height = token.line_height();
    let id = token.token().id().as_ref();
    if id == BULLET_ID {
        return div()
            .flex()
            .items_center()
            .h(height)
            .pl(px(8.))
            .pr(px(9.))
            .child(div().size(px(5.)).rounded_full().bg(color))
            .into_any_element();
    }
    if let Some(label) = id.strip_prefix(ORDERED_PREFIX) {
        return div()
            .flex()
            .items_center()
            .justify_end()
            .h(height)
            .min_w(px(24.))
            .pl(px(6.))
            .pr(px(6.))
            .text_size(ui::text::BODY)
            .line_height(height)
            .font_features(ui::even_digits())
            .text_color(color)
            .child(label.to_owned())
            .into_any_element();
    }
    if id == TASK_OPEN_ID {
        return div()
            .flex()
            .items_center()
            .h(height)
            .pl(px(6.))
            .pr(px(7.))
            .child(
                div()
                    .size(px(13.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(color),
            )
            .into_any_element();
    }
    if id == TASK_DONE_ID {
        return div()
            .flex()
            .items_center()
            .h(height)
            .pl(px(6.))
            .pr(px(7.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(13.))
                    .rounded(px(3.))
                    .bg(color)
                    .child(ui::icon("check").size(px(10.)).text_color(look.raise)),
            )
            .into_any_element();
    }
    if let Some(label) = id.strip_prefix(MENTION_PREFIX) {
        return div()
            .flex()
            .items_center()
            .h(height)
            .px(px(5.))
            .rounded(ui::corner::SMALL)
            .bg(look.pick)
            .text_size(ui::text::CONTROL)
            .text_color(look.text)
            .child(label.to_owned())
            .into_any_element();
    }
    div()
        .child(token.token().label().clone())
        .into_any_element()
}

fn build_content(text: &str, selections: &[(Range<usize>, bool)]) -> InputContent {
    let mut content = InputContent::new(text.to_owned());
    for item in compose::list_markers(text) {
        let splits_selection = selections.iter().any(|(selected, _)| {
            (item.marker.start < selected.start && selected.start < item.marker.end)
                || (item.marker.start < selected.end && selected.end < item.marker.end)
        });
        if splits_selection {
            continue;
        }
        let raw = &text[item.marker.clone()];
        let token = InlineToken::new(id_of(&item.kind), raw.to_owned());
        content = content
            .with_token(item.marker, token)
            .expect("list_markers produces valid non-overlapping ranges");
    }
    for mention in meh_client::artifact_mentions::mention_tokens(text) {
        let splits_selection = selections.iter().any(|(selected, _)| {
            (mention.range.start < selected.start && selected.start < mention.range.end)
                || (mention.range.start < selected.end && selected.end < mention.range.end)
        });
        if splits_selection {
            continue;
        }
        let raw = &text[mention.range.clone()];
        let token = InlineToken::new(format!("{MENTION_PREFIX}{}", mention.label), raw.to_owned());
        if let Ok(next) = content.clone().with_token(mention.range, token) {
            content = next;
        }
    }
    content
}

fn id_of(kind: &MarkerKind) -> String {
    match kind {
        MarkerKind::Bullet => BULLET_ID.to_owned(),
        MarkerKind::Ordered { label } => format!("{ORDERED_PREFIX}{label}"),
        MarkerKind::Task { checked: false } => TASK_OPEN_ID.to_owned(),
        MarkerKind::Task { checked: true } => TASK_DONE_ID.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn builds_tokens_for_bullets_ordered_and_tasks() {
        let text = "intro\n* star\n- dash\n1. one\n2) two\n- [ ] open\n* [x] done";
        let built = build_content(text, &[]);
        let spans: Vec<_> = built
            .tokens()
            .iter()
            .map(|span| (span.token().id().as_ref(), span.token().text().as_ref()))
            .collect();
        assert_eq!(
            spans,
            vec![
                (BULLET_ID, "* "),
                (BULLET_ID, "- "),
                ("ordered:1.", "1. "),
                ("ordered:2)", "2) "),
                (TASK_OPEN_ID, "- [ ] "),
                (TASK_DONE_ID, "* [x] "),
            ]
        );
    }

    #[test]
    fn skips_tokens_that_split_a_selection() {
        let text = "* one\n- two";
        let built = build_content(text, &[(1..1, false)]);
        let spans: Vec<_> = built
            .tokens()
            .iter()
            .map(|span| span.token().text().as_ref())
            .collect();
        assert_eq!(spans, vec!["- "]);
    }
}
