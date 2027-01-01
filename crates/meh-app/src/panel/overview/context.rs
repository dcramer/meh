use super::{super::layout::AROUND, parts::CARD_SIDES};
use crate::{
    settings::meters::bar,
    shell::Shell,
    theme::look,
    ui::{self, Outlined as _},
    ui_inspector::room,
};
use gpui_kit::*;
use meh_client::context_usage::of_thread;

impl Shell {
    pub(super) fn render_context(&self, cx: &App) -> Option<Stateful<Div>> {
        let index = &self.hub.read(cx).index;
        let used = of_thread(&index.threads.get(&self.side.thread?)?.summary)?;
        let look = look(cx);
        let level = if used.is_high { look.text } else { look.quiet };
        let words = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child("Context")
            .child(div().text_color(level).child(used.says.clone()));
        let card = div()
            .id("context")
            .relative()
            .children(room("Context".into()))
            .role(Role::Meter)
            .aria_label(format!("Context, {}", used.says))
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(6.))
            .mx(px(AROUND))
            .mb(px(AROUND))
            .px(CARD_SIDES)
            .pt(px(9.))
            .pb(px(12.))
            .rounded(ui::corner::CARD)
            .outlined(&look)
            .text_size(ui::text::CONTROL)
            .child(words)
            .children(used.share.map(|share| bar(share, level, cx)));
        Some(card)
    }
}
