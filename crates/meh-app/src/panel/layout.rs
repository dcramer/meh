use crate::{titlebar, ui};
use gpui_kit::*;

pub(crate) const AROUND: f32 = 16.;
pub(crate) const TOP_INSET: f32 = AROUND - (titlebar::HEADER - ui::TAB) / 2.;
pub(crate) const BAR_TO_CONTENT: f32 = 18.;
pub(crate) const CONTROL_TO_CONTENT: f32 = 10.;
pub(crate) const SECTION_GAP: f32 = 16.;
pub(crate) const ITEM_GAP: f32 = 12.;

enum TopBar {
    Toolbar(AnyElement),
    Control(AnyElement),
    RawControl(AnyElement),
}

#[derive(Default)]
pub(crate) struct CardFrame {
    bars: Vec<TopBar>,
    banners: Vec<AnyElement>,
}

impl CardFrame {
    pub(crate) fn toolbar(mut self, bar: impl IntoElement) -> Self {
        self.bars.push(TopBar::Toolbar(bar.into_any_element()));
        self
    }

    pub(crate) fn control(mut self, bar: impl IntoElement) -> Self {
        self.bars.push(TopBar::Control(bar.into_any_element()));
        self
    }

    pub(crate) fn control_some(mut self, bar: Option<impl IntoElement>) -> Self {
        if let Some(bar) = bar {
            self.bars.push(TopBar::Control(bar.into_any_element()));
        }
        self
    }

    pub(crate) fn raw_control_some(mut self, bar: Option<impl IntoElement>) -> Self {
        if let Some(bar) = bar {
            self.bars.push(TopBar::RawControl(bar.into_any_element()));
        }
        self
    }

    pub(crate) fn banners(mut self, banners: impl IntoIterator<Item = AnyElement>) -> Self {
        self.banners.extend(banners);
        self
    }

    pub(crate) fn finish_with_top(self, body: impl FnOnce(Pixels) -> AnyElement) -> AnyElement {
        let has_top = !self.bars.is_empty() || !self.banners.is_empty();
        let body_top = if has_top { px(0.) } else { px(TOP_INSET) };
        let top_inset = px(TOP_INSET);
        let bars_empty = self.bars.is_empty();
        let bars = self.bars.into_iter().enumerate().map(|(at, bar)| {
            let pt = if at == 0 { top_inset } else { px(0.) };
            match bar {
                TopBar::Toolbar(el) => div()
                    .flex_none()
                    .px(px(AROUND))
                    .pt(pt)
                    .pb(px(BAR_TO_CONTENT))
                    .child(el),
                TopBar::Control(el) => div()
                    .flex_none()
                    .px(px(AROUND))
                    .pt(pt)
                    .pb(px(CONTROL_TO_CONTENT))
                    .child(el),
                TopBar::RawControl(el) => div()
                    .flex_none()
                    .pt(pt)
                    .pb(px(CONTROL_TO_CONTENT))
                    .child(el),
            }
        });
        let banners = (!self.banners.is_empty()).then(|| {
            let pt = if bars_empty { top_inset } else { px(0.) };
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(ITEM_GAP))
                .px(px(AROUND))
                .pt(pt)
                .pb(px(ITEM_GAP))
                .children(self.banners)
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(ui::text::CONTROL)
            .children(bars)
            .children(banners)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(body(body_top)),
            )
            .into_any_element()
    }

    pub(crate) fn finish(self, body: impl IntoElement) -> AnyElement {
        self.finish_with_top(|_| body.into_any_element())
    }

    pub(crate) fn finish_padded(self, content: Option<AnyElement>) -> AnyElement {
        self.finish_with_top(|body_top| {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .px(px(AROUND))
                .pt(body_top)
                .pb(px(AROUND))
                .children(content)
                .into_any_element()
        })
    }
}

pub(crate) fn padded_scroll(
    id: impl Into<ElementId>,
    scroll: &ScrollHandle,
    max_width: Option<Pixels>,
    content: impl IntoElement,
) -> AnyElement {
    let mut inner = div()
        .px(px(AROUND))
        .pt(px(TOP_INSET))
        .pb(px(AROUND))
        .child(content);
    if let Some(max_w) = max_width {
        inner = inner.max_w(max_w);
    }
    ui::vertical_scroll(id, scroll, inner)
        .size_full()
        .into_any_element()
}

pub(crate) fn message(content: impl IntoElement) -> AnyElement {
    message_with_top(px(TOP_INSET), content)
}

pub(crate) fn message_with_top(top_pad: Pixels, content: impl IntoElement) -> AnyElement {
    div()
        .px(px(AROUND))
        .pt(top_pad)
        .child(content)
        .into_any_element()
}

pub(crate) fn aligned_note(content: impl IntoElement) -> AnyElement {
    div()
        .px(px(ui::LIST_ROW_SIDES))
        .child(content)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn what_a_tab_shows_starts_as_far_below_it_as_from_the_side() {
        let below_tab = (titlebar::HEADER - ui::TAB) / 2.;
        assert_eq!(below_tab + TOP_INSET, AROUND);
    }

    #[test]
    fn toolbars_keep_more_breathing_room_than_compact_controls() {
        const {
            assert!(BAR_TO_CONTENT > CONTROL_TO_CONTENT);
        }
    }
}
