use super::line::{self, Line};
use crate::{look::Look, ui::mono};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

const CANT_SHOW: &str = "Can't show this one. It may be a binary file.";

pub(super) fn diff(path: &str, text: &str, key: &str, look: &Look) -> AnyElement {
    let mut header = true;
    let lines: Vec<_> = text
        .lines()
        .filter_map(|line| {
            if line.starts_with("@@") {
                header = false;
            } else if header {
                return None;
            }
            let (back, front) = match line.bytes().next() {
                Some(b'+') => (Some(look.added_row), look.text),
                Some(b'-') => (Some(look.removed_row), look.text),
                Some(b'@') => (None, look.faint),
                Some(b'\\') => (None, look.faint),
                _ => (None, look.code),
            };
            Some((line.replace('\t', "    "), back, front))
        })
        .collect();
    let empty = lines.is_empty();
    code_box(Some(path), key, look)
        .when(empty, |lines_| {
            lines_.child(div().px(px(12.)).text_color(look.quiet).child(CANT_SHOW))
        })
        .child(line_list(key, lines))
        .into_any_element()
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
                        .px(px(16.))
                        .whitespace_nowrap()
                        .font_family(crate::look::MONO)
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
    use super::longest;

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
}
