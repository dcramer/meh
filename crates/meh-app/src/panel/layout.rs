use crate::{theme::AppTheme, ui};
use gpui_kit::*;

pub(crate) const AROUND: f32 = 16.;
const TOP_IN_SPLIT: f32 =
    AROUND - (super::split_bar::SPLIT_BAR_HEIGHT - super::split_bar::TAB_HEIGHT) / 2.;
pub(crate) const BAR_TO_CONTENT: f32 = 18.;
pub(crate) const CONTROL_TO_CONTENT: f32 = 10.;
pub(crate) const SECTION_GAP: f32 = 16.;
pub(crate) const ITEM_GAP: f32 = 12.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CardHost {
    TitledPane,
    SplitPane,
    MainTab,
}

impl CardHost {
    pub(crate) fn from_in_tab(in_tab: bool) -> Self {
        if in_tab {
            Self::MainTab
        } else {
            Self::SplitPane
        }
    }

    pub(crate) fn top_inset(self) -> Pixels {
        match self {
            Self::TitledPane => px(0.),
            Self::SplitPane => px(TOP_IN_SPLIT),
            Self::MainTab => px(AROUND),
        }
    }

    pub(crate) fn ground(self, look: &AppTheme) -> Rgba {
        match self {
            Self::TitledPane | Self::SplitPane => look.panel,
            Self::MainTab => look.ink,
        }
    }
}

enum TopBar {
    Toolbar(AnyElement),
    Control(AnyElement),
    RawControl(AnyElement),
}

pub(crate) struct CardFrame {
    host: CardHost,
    bars: Vec<TopBar>,
    banners: Vec<AnyElement>,
}

impl CardFrame {
    pub(crate) fn new(host: CardHost) -> Self {
        Self {
            host,
            bars: Vec::new(),
            banners: Vec::new(),
        }
    }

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
        let body_top = if has_top {
            px(0.)
        } else {
            self.host.top_inset()
        };
        let top_inset = self.host.top_inset();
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
    host: CardHost,
    max_width: Option<Pixels>,
    content: impl IntoElement,
) -> AnyElement {
    let mut inner = div()
        .px(px(AROUND))
        .pt(host.top_inset())
        .pb(px(AROUND))
        .child(content);
    if let Some(max_w) = max_width {
        inner = inner.max_w(max_w);
    }
    ui::vertical_scroll(id, scroll, inner)
        .size_full()
        .into_any_element()
}

pub(crate) fn message(host: CardHost, content: impl IntoElement) -> AnyElement {
    message_with_top(host.top_inset(), content)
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
    use crate::{
        panel::split_bar::{SPLIT_BAR_HEIGHT, TAB_HEIGHT},
        titlebar,
    };
    use std::prelude::v1::test;

    #[test]
    fn split_bar_matches_titled_header_and_card_top_matches_side_inset() {
        assert_eq!(SPLIT_BAR_HEIGHT, titlebar::HEADER);
        let below_tab_pill = (SPLIT_BAR_HEIGHT - TAB_HEIGHT) / 2.;
        assert_eq!(
            below_tab_pill + f32::from(CardHost::SplitPane.top_inset()),
            AROUND
        );
        assert_eq!(f32::from(CardHost::MainTab.top_inset()), AROUND);
        assert_eq!(f32::from(CardHost::TitledPane.top_inset()), 0.);
    }

    #[test]
    fn toolbars_keep_more_breathing_room_than_compact_controls() {
        const {
            assert!(BAR_TO_CONTENT > CONTROL_TO_CONTENT);
        }
    }
}
