use super::line::{self, Line};
use crate::{
    look::{Look, MONO, mix},
    names::Named as _,
    ui::{self, Ring as _, mono},
};
use gpui_kit::{
    base::SelectableText, component::scroll::ScrollableElement as _, prelude::FluentBuilder as _, *,
};
use meh_client::{
    diff::{self, LineKind, Span},
    syntax::{self, Language, Token, TokenKind},
};
use std::{ops::Range, rc::Rc};

const CANT_SHOW: &str = "Can't show this one. It may be a binary file.";
const NO_CHANGES: &str = "No changes to show.";
const INITIAL_LINES: usize = 400;
const DIFF_LINE_HEIGHT: f32 = 21.;

pub(super) type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

pub(super) struct FileHeader<'a> {
    pub id: SharedString,
    pub path: &'a str,
    pub counts: Option<(u32, u32)>,
    pub unfolded: Option<bool>,
    pub wrap: Option<(bool, ClickHandler)>,
    pub on_open_file: Option<ClickHandler>,
    pub on_toggle: Option<ClickHandler>,
}

pub(super) struct DiffBody<'a> {
    pub path: &'a str,
    pub text: &'a str,
    pub key: &'a str,
    pub wrap: bool,
    pub expanded: bool,
    pub on_show_all: ClickHandler,
}

pub(super) struct StandaloneDiff<'a> {
    pub path: &'a str,
    pub text: &'a str,
    pub key: &'a str,
    pub wrap: bool,
    pub expanded: bool,
    pub on_toggle_wrap: ClickHandler,
    pub on_open_file: Option<ClickHandler>,
    pub on_show_all: ClickHandler,
}

pub(super) fn tool_pill(
    id: SharedString,
    label: &'static str,
    active: bool,
    look: &Look,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .named(label)
        .tab_index(0)
        .cursor_pointer()
        .flex_none()
        .px(px(7.))
        .py(px(3.))
        .rounded(px(5.))
        .text_size(px(11.5))
        .line_height(px(15.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if active { look.text } else { look.quiet })
        .when(active, |pill| pill.bg(look.raise_2))
        .hover(|pill| {
            pill.bg(if active { look.raise_2 } else { look.raise })
                .text_color(look.text)
        })
        .ring(look.focus)
        .on_click(on_click)
        .child(label)
}

pub(super) fn file_card_header(header: FileHeader<'_>, look: &Look) -> Stateful<Div> {
    let FileHeader {
        id,
        path,
        counts,
        unfolded,
        wrap,
        on_open_file,
        on_toggle,
    } = header;
    let path_label = path_styled(path, look);
    let head = div()
        .id(id.clone())
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .py(px(8.))
        .bg(look.raise)
        .children(unfolded.map(|is_open| {
            let icon = if is_open {
                "chevron-down"
            } else {
                "chevron-right"
            };
            ui::icon(icon)
                .size(px(13.))
                .flex_none()
                .text_color(look.quiet)
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(MONO)
                .text_size(px(12.5))
                .line_height(px(18.))
                .truncate()
                .child(path_label),
        )
        .when_some(counts, |head, (added, removed)| {
            head.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .font_family(MONO)
                    .font_features(ui::even_digits())
                    .text_size(px(12.))
                    .child(div().text_color(look.added).child(format!("+{added}")))
                    .child(div().text_color(look.removed).child(format!("−{removed}"))),
            )
        })
        .when_some(wrap, |head, (is_wrapped, on_toggle_wrap)| {
            head.child(tool_pill(
                SharedString::from(format!("{id}-wrap")),
                "Wrap",
                is_wrapped,
                look,
                move |event, window, cx| {
                    cx.stop_propagation();
                    on_toggle_wrap(event, window, cx);
                },
            ))
        })
        .when_some(on_open_file, |head, on_open| {
            head.child(tool_pill(
                SharedString::from(format!("{id}-open")),
                "Open",
                false,
                look,
                move |event, window, cx| {
                    cx.stop_propagation();
                    on_open(event, window, cx);
                },
            ))
        });

    match on_toggle {
        Some(on_toggle) => head
            .role(Role::Button)
            .named(path.to_owned())
            .tab_index(0)
            .cursor_pointer()
            .hover(|style| style.bg(look.raise_2))
            .ring(look.focus)
            .on_click(move |event, window, cx| on_toggle(event, window, cx)),
        None => head,
    }
}

pub(super) fn diff(spec: StandaloneDiff<'_>, look: &Look) -> AnyElement {
    let StandaloneDiff {
        path,
        text,
        key,
        wrap,
        expanded,
        on_toggle_wrap,
        on_open_file,
        on_show_all,
    } = spec;
    let parsed = diff::parse(text);
    let counts = (!parsed.is_empty()).then_some((parsed.added, parsed.removed));
    let header = file_card_header(
        FileHeader {
            id: SharedString::from(format!("diff-head-{key}")),
            path,
            counts,
            unfolded: None,
            wrap: Some((wrap, on_toggle_wrap)),
            on_open_file,
            on_toggle: None,
        },
        look,
    );
    let body = render_parsed_diff(
        &parsed,
        DiffBody {
            path,
            text,
            key,
            wrap,
            expanded,
            on_show_all,
        },
        look,
    );
    div()
        .id(SharedString::from(format!("diff-card-{key}")))
        .flex()
        .flex_col()
        .rounded(px(8.))
        .overflow_hidden()
        .bg(look.panel)
        .child(header)
        .child(body)
        .into_any_element()
}

pub(super) fn diff_body(body: DiffBody<'_>, look: &Look) -> AnyElement {
    let parsed = diff::parse(body.text);
    render_parsed_diff(&parsed, body, look)
}

fn render_parsed_diff(parsed: &diff::ParsedDiff, body: DiffBody<'_>, look: &Look) -> AnyElement {
    let DiffBody {
        path,
        text: raw_text,
        key,
        wrap,
        expanded,
        on_show_all,
    } = body;
    if parsed.is_empty() {
        let message = if parsed.is_binary || !raw_text.trim().is_empty() {
            CANT_SHOW
        } else {
            NO_CHANGES
        };
        return div()
            .px(px(12.))
            .py(px(10.))
            .text_size(ui::CONTROL)
            .text_color(look.quiet)
            .child(message)
            .into_any_element();
    }

    let language = Language::from_path(path);
    let digits = parsed.max_line_number().max(99).to_string().len();
    let num_width = px((digits as f32 * 7. + 10.).max(34.));
    let limit = if expanded { usize::MAX } else { INITIAL_LINES };
    let total_lines: usize = parsed.hunks.iter().map(|hunk| hunk.lines.len()).sum();

    let mut shown = 0_usize;
    let mut order = 0_u64;
    let mut hunks = Vec::new();

    for (hunk_idx, hunk) in parsed.hunks.iter().enumerate() {
        if shown >= limit {
            break;
        }
        let mut syntax_state = syntax::State::default();
        let hunk_bg = mix(look.panel, look.raise, 0.45);
        let hunk_header = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .py(px(5.))
            .bg(hunk_bg)
            .font_family(MONO)
            .text_size(px(11.5))
            .line_height(px(18.))
            .child(
                div()
                    .flex_none()
                    .font_features(ui::even_digits())
                    .text_color(look.quiet)
                    .child(hunk.range_label()),
            )
            .when(!hunk.context.is_empty(), |bar| {
                bar.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(look.faint)
                        .child(hunk.context.clone()),
                )
            });

        let mut line_rows = Vec::new();
        for (line_idx, line) in hunk.lines.iter().enumerate() {
            if shown >= limit {
                break;
            }
            shown += 1;
            order += 1;
            let tokens = syntax::highlight_line(language, &line.text, &mut syntax_state);
            let (row_bg, word_bg, accent, sign, base_color) = match line.kind {
                LineKind::Added => (
                    Some(look.added_row),
                    Some(look.added_word),
                    Some(look.added),
                    "+",
                    look.text,
                ),
                LineKind::Removed => (
                    Some(look.removed_row),
                    Some(look.removed_word),
                    Some(look.removed),
                    "−",
                    look.text,
                ),
                LineKind::Context => (None, None, None, "", look.code),
            };
            let highlights =
                merge_highlights(line.text.len(), &tokens, &line.changed, word_bg, look);
            let display = if line.text.is_empty() {
                SharedString::new_static(" ")
            } else {
                SharedString::from(line.text.clone())
            };
            let line_id = SharedString::from(format!("dl-{key}-{hunk_idx}-{line_idx}"));
            let old_label = line.old_number.map(|n| n.to_string()).unwrap_or_default();
            let new_label = line.new_number.map(|n| n.to_string()).unwrap_or_default();
            let old_color = if line.kind == LineKind::Removed {
                look.removed
            } else {
                look.faint
            };
            let new_color = if line.kind == LineKind::Added {
                look.added
            } else {
                look.faint
            };
            let old_opacity = if line.kind == LineKind::Removed {
                0.85
            } else {
                0.6
            };
            let new_opacity = if line.kind == LineKind::Added {
                0.85
            } else {
                0.6
            };

            let code_cell = div()
                .flex_1()
                .min_w_0()
                .pl(px(2.))
                .font_family(MONO)
                .text_size(px(12.5))
                .line_height(px(DIFF_LINE_HEIGHT))
                .text_color(base_color)
                .when(!wrap, |cell| cell.whitespace_nowrap())
                .child(
                    SelectableText::new(line_id, display)
                        .document_order(order)
                        .highlights(highlights),
                );

            let row = div()
                .flex()
                .items_stretch()
                .w_full()
                .pr(px(12.))
                .when_some(row_bg, |row, bg| row.bg(bg))
                .child(
                    div()
                        .flex_none()
                        .w(px(3.))
                        .when_some(accent, |bar, color| bar.bg(color)),
                )
                .child(
                    div()
                        .flex_none()
                        .w(num_width)
                        .pr(px(8.))
                        .font_family(MONO)
                        .font_features(ui::even_digits())
                        .text_size(px(11.))
                        .line_height(px(DIFF_LINE_HEIGHT))
                        .text_right()
                        .text_color(old_color)
                        .opacity(old_opacity)
                        .child(old_label),
                )
                .child(
                    div()
                        .flex_none()
                        .w(num_width)
                        .pr(px(8.))
                        .font_family(MONO)
                        .font_features(ui::even_digits())
                        .text_size(px(11.))
                        .line_height(px(DIFF_LINE_HEIGHT))
                        .text_right()
                        .text_color(new_color)
                        .opacity(new_opacity)
                        .child(new_label),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(18.))
                        .font_family(MONO)
                        .text_size(px(12.5))
                        .line_height(px(DIFF_LINE_HEIGHT))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_center()
                        .when_some(accent, |cell, color| cell.text_color(color))
                        .child(sign),
                )
                .child(code_cell);

            line_rows.push(row);
        }

        let lines_col = div().flex().flex_col().py(px(4.)).children(line_rows);
        let lines_area: AnyElement = if wrap {
            lines_col.into_any_element()
        } else {
            div()
                .id(SharedString::from(format!("diff-x-{key}-{hunk_idx}")))
                .w_full()
                .overflow_x_scrollbar()
                .child(lines_col.min_w_full())
                .into_any_element()
        };

        hunks.push(
            div()
                .flex()
                .flex_col()
                .when(hunk_idx > 0, |section| section.pt(px(2.)))
                .child(hunk_header)
                .child(lines_area),
        );
    }

    let remaining = total_lines.saturating_sub(shown);
    div()
        .flex()
        .flex_col()
        .children(hunks)
        .when(remaining > 0, |body| {
            body.child(
                div()
                    .id(SharedString::from(format!("diff-more-{key}")))
                    .role(Role::Button)
                    .tab_index(0)
                    .cursor_pointer()
                    .px(px(12.))
                    .py(px(8.))
                    .bg(look.raise)
                    .hover(|btn| btn.bg(look.raise_2).text_color(look.text))
                    .ring(look.focus)
                    .text_size(px(12.))
                    .text_color(look.quiet)
                    .text_center()
                    .child(format!("Show {remaining} more lines"))
                    .on_click(move |event, window, cx| on_show_all(event, window, cx)),
            )
        })
        .into_any_element()
}

fn path_styled(path: &str, look: &Look) -> StyledText {
    let text = SharedString::from(path.to_owned());
    match path.rfind('/') {
        Some(slash) => {
            let dir_end = slash + 1;
            let mut highlights = vec![(0..dir_end, HighlightStyle::color(look.quiet.into()))];
            if dir_end < path.len() {
                highlights.push((
                    dir_end..path.len(),
                    HighlightStyle {
                        color: Some(look.text.into()),
                        font_weight: Some(FontWeight::MEDIUM),
                        ..Default::default()
                    },
                ));
            }
            StyledText::new(text).with_highlights(highlights)
        }
        None => StyledText::new(text).with_highlights([(
            0..path.len(),
            HighlightStyle {
                color: Some(look.text.into()),
                font_weight: Some(FontWeight::MEDIUM),
                ..Default::default()
            },
        )]),
    }
}

fn token_color(kind: TokenKind, look: &Look) -> Rgba {
    match kind {
        TokenKind::Keyword => look.terminal[5],
        TokenKind::String => look.terminal[3],
        TokenKind::Comment => look.faint,
        TokenKind::Number => look.terminal[6],
        TokenKind::Type => look.terminal[4],
        TokenKind::Key => look.terminal[6],
        TokenKind::Code => look.terminal[4],
    }
}

fn merge_highlights(
    len: usize,
    tokens: &[Token],
    changed: &[Span],
    word_bg: Option<Rgba>,
    look: &Look,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if len == 0 || (tokens.is_empty() && changed.is_empty()) {
        return Vec::new();
    }
    let mut points = Vec::with_capacity(tokens.len() * 2 + changed.len() * 2);
    for token in tokens {
        if token.start < token.end && token.end <= len {
            points.push(token.start);
            points.push(token.end);
        }
    }
    for span in changed {
        if span.start < span.end && span.end <= len {
            points.push(span.start);
            points.push(span.end);
        }
    }
    points.sort_unstable();
    points.dedup();

    let mut out = Vec::new();
    for pair in points.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start >= end {
            continue;
        }
        let is_changed = changed
            .iter()
            .any(|span| span.start <= start && end <= span.end);
        if is_changed && let Some(bg) = word_bg {
            out.push((
                start..end,
                HighlightStyle {
                    color: Some(look.text.into()),
                    background_color: Some(bg.into()),
                    ..Default::default()
                },
            ));
            continue;
        }
        if let Some(token) = tokens
            .iter()
            .find(|token| token.start <= start && end <= token.end)
        {
            out.push((
                start..end,
                HighlightStyle::color(token_color(token.kind, look).into()),
            ));
        }
    }
    out
}

pub(super) fn code(
    path: Option<&str>,
    text: &str,
    line: Option<(u32, Option<(&Line, &ScrollHandle)>)>,
    key: &str,
    look: &Look,
) -> AnyElement {
    let marked = line.map(|(line, _)| line as usize);
    let lines: Vec<_> = text
        .lines()
        .zip(1..)
        .map(|(line, number)| {
            let is_marked = Some(number) == marked;
            let (back, front) = match is_marked {
                true => (Some(look.raise_2), look.text),
                false => (None, look.code),
            };
            (line.replace('\t', "    "), back, front)
        })
        .collect();
    let shown = line.and_then(|(_, shown)| shown);
    let goes = shown.and_then(|(line, panel)| line.brings_into_view(lines.len(), panel));
    let list =
        line_list(key, lines).when_some(shown, |list, (line, _)| list.track_scroll(&line.list));
    code_box(path, key, look)
        .child(div().relative().children(goes).child(list))
        .into_any_element()
}

fn code_box(path: Option<&str>, key: &str, look: &Look) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("code-{key}")))
        .flex()
        .flex_col()
        .mx(px(-16.))
        .children(path.map(|path| {
            mono(path.to_owned())
                .px(px(16.))
                .pb(px(8.))
                .text_color(look.quiet)
        }))
}

fn line_list(key: &str, lines: Vec<(String, Option<Rgba>, Rgba)>) -> UniformList {
    let count = lines.len();
    let longest = longest(lines.iter().map(|(text, ..)| text.as_str()));
    let lines = Rc::new(lines);
    let height = px((count as f32 * line::HEIGHT).min(2400.));
    uniform_list(
        SharedString::from(format!("lines-{key}")),
        count,
        move |range, _, _| {
            range
                .map(|at| {
                    let (text, back, front) = &lines[at];
                    div()
                        .h(px(line::HEIGHT))
                        .line_height(px(line::HEIGHT))
                        .px(px(16.))
                        .whitespace_nowrap()
                        .font_family(MONO)
                        .text_size(px(12.))
                        .text_color(*front)
                        .when_some(*back, |line, back| line.bg(back))
                        .child(text.clone())
                })
                .collect()
        },
    )
    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
    .with_width_from_item(longest)
    .h(height)
    .w_full()
}

fn longest<'a>(lines: impl Iterator<Item = &'a str>) -> Option<usize> {
    let widths = lines.map(|line| line.chars().count()).enumerate();
    widths.max_by_key(|(_, width)| *width).map(|(at, _)| at)
}

#[cfg(test)]
mod tests {
    use super::{longest, merge_highlights};
    use crate::look::Look;
    use meh_client::{
        diff::Span,
        look::{self, Theme},
        syntax::{Token, TokenKind},
    };

    #[test]
    fn code_is_as_wide_as_its_longest_line() {
        let diff = [
            "@@ -1 +1 @@",
            "-let short = 1;",
            "+let much_longer = 1;",
            "",
        ];
        assert_eq!(longest(diff.into_iter()), Some(2));
        assert_eq!(longest([].into_iter()), None);
    }

    #[test]
    fn merged_highlights_stay_ordered_and_non_overlapping() {
        let look = Look::from(look::Look::of(Theme::SentryDark, true));
        let tokens = [
            Token {
                start: 0,
                end: 3,
                kind: TokenKind::Keyword,
            },
            Token {
                start: 10,
                end: 20,
                kind: TokenKind::String,
            },
        ];
        let changed = [Span { start: 12, end: 18 }];
        let merged = merge_highlights(24, &tokens, &changed, Some(look.added_word), &look);
        assert_eq!(merged.len(), 4);
        assert_eq!(merged[0].0, 0..3);
        assert_eq!(merged[1].0, 10..12);
        assert_eq!(merged[2].0, 12..18);
        assert!(merged[2].1.background_color.is_some());
        assert_eq!(merged[3].0, 18..20);
    }
}
