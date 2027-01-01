use super::{OpenCard, OpenCardArgs, RenderCardCtx, watch};
use crate::{automations::detail::AutomationDetailView, panel::layout, shell::Shell};
use gpui_kit::*;
use meh_proto::id::AutomationId;

pub(crate) struct AutomationCard {
    view: Entity<AutomationDetailView>,
    scroll: ScrollHandle,
    _watching: [Subscription; 2],
}

impl AutomationCard {
    pub(crate) fn open(
        automation: AutomationId,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let view = cx.new(|cx| AutomationDetailView::new(automation, args.hub, window, cx));
        let watching = watch(&view, window, cx);
        Self {
            view,
            scroll: ScrollHandle::new(),
            _watching: watching,
        }
    }
}

impl OpenCard for AutomationCard {
    fn can_reopen(&self, cx: &App) -> bool {
        !self.view.read(cx).has_unsaved_edits(cx)
    }

    fn shown(&mut self, _: &mut Window, cx: &mut App) {
        self.view.update(cx, |view, _| view.shown());
    }

    fn hidden(&mut self, _: &mut Window, cx: &mut App) {
        self.view.update(cx, |view, _| view.hidden());
    }

    fn render(&mut self, _: &RenderCardCtx<'_>, _: &mut Window, _: &mut App) -> AnyElement {
        layout::padded_scroll(
            "automation-card-scroll",
            &self.scroll,
            Some(px(560.)),
            self.view.clone(),
        )
    }

    fn reconnected(&mut self, _: &mut Window, cx: &mut App) {
        self.view.read(cx).asks_again();
    }
}
