use super::text;
use crate::theme::look;
use gpui_kit::component::text::{TextView, TextViewState, TextViewStyle};
use gpui_kit::*;
use std::sync::Arc;

pub fn markdown(
    id: SharedString,
    text: impl Into<SharedString>,
    heading: fn(u8) -> Pixels,
    under_code: Option<Rgba>,
    cx: &App,
    follow: impl Fn(&str, &mut Window, &mut App) + Send + Sync + 'static,
) -> AnyElement {
    let view = TextView::markdown(id, text.into());
    styled_markdown(view, heading, under_code, cx, follow)
}

pub fn parsed_markdown(
    state: &Entity<TextViewState>,
    heading: fn(u8) -> Pixels,
    under_code: Option<Rgba>,
    cx: &App,
    follow: impl Fn(&str, &mut Window, &mut App) + Send + Sync + 'static,
) -> AnyElement {
    styled_markdown(TextView::new(state), heading, under_code, cx, follow)
}

pub fn compact_markdown(state: &Entity<TextViewState>, cx: &App) -> AnyElement {
    let look = look(cx);
    let under_code = crate::theme::faint_ground(&look);
    let code = StyleRefinement::default()
        .border_0()
        .bg(under_code)
        .px(px(6.))
        .py(px(4.));
    let style = TextViewStyle::default()
        .paragraph_gap(rems(0.25))
        .heading_font_size(|level, _| match level {
            1 => px(13.),
            _ => px(12.),
        })
        .code_block(code)
        .inline_code(HighlightStyle {
            background_color: Some(Hsla::from(under_code)),
            ..Default::default()
        })
        .table_head(StyleRefinement::default().text_color(look.quiet));
    TextView::new(state)
        .image_source(|_| ImageSource::Custom(Arc::new(|_, _| None)))
        .link(|_, _| None)
        .style(style)
        .selectable(false)
        .cursor_pointer()
        .text_size(text::NOTE)
        .line_height(px(17.))
        .text_color(look.quiet)
        .into_any_element()
}

fn styled_markdown(
    view: TextView,
    heading: fn(u8) -> Pixels,
    under_code: Option<Rgba>,
    cx: &App,
    follow: impl Fn(&str, &mut Window, &mut App) + Send + Sync + 'static,
) -> AnyElement {
    let look = look(cx);
    let code = StyleRefinement::default().border_0();
    let code = match under_code {
        Some(ground) => code.bg(ground),
        None => code.bg(transparent_black()).p_0(),
    };
    let style = TextViewStyle::default()
        .heading_font_size(move |level, _| heading(level))
        .code_block(code)
        .inline_code(HighlightStyle {
            background_color: under_code.map(Hsla::from),
            ..Default::default()
        })
        .table_head(StyleRefinement::default().text_color(look.quiet));
    view.image_source(|_| ImageSource::Custom(Arc::new(|_, _| None)))
        .style(style)
        .on_link_click(move |url, _, window, cx| follow(url, window, cx))
        .selectable(true)
        .text_size(text::CONTROL)
        .line_height(relative(1.5))
        .text_color(look.text)
        .into_any_element()
}
