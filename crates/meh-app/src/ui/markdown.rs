use super::text;
use crate::theme::look;
use gpui_kit::base::text as compact;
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

pub const COMPACT_LINE: f32 = 17.;

pub fn compact_markdown(state: &Entity<TextViewState>, cx: &App) -> AnyElement {
    let look = look(cx);
    let bare = StyleRefinement::default()
        .border_0()
        .bg(transparent_black())
        .p_0();
    let style = compact::TextViewStyle::from_theme(&gpui_kit::base::Theme::global(cx))
        .with_foreground(look.quiet.into())
        .with_muted_foreground(look.quiet.into())
        .with_link(look.quiet.into())
        .with_border(look.line.into())
        .with_paragraph_gap(rems(0.))
        .with_heading(|_| {
            StyleRefinement::default()
                .text_size(text::NOTE)
                .line_height(px(COMPACT_LINE))
                .font_weight(FontWeight::MEDIUM)
                .p_0()
        })
        .with_code_block(bare.clone())
        .with_inline_code(HighlightStyle {
            background_color: Some(transparent_black()),
            ..HighlightStyle::default()
        })
        .with_inline_code_style(bare)
        .with_table_head(StyleRefinement::default().text_color(look.quiet));
    compact::TextView::new(state)
        .image_source(|_| ImageSource::Custom(Arc::new(|_, _| None)))
        .link(|_, _| None)
        .style(style)
        .selectable(false)
        .cursor_pointer()
        .text_size(text::NOTE)
        .line_height(px(COMPACT_LINE))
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
