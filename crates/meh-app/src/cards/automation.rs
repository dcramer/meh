use super::{OpenCard, OpenCardArgs, RenderCardCtx, watch};
use crate::{automations::detail::AutomationDetailView, panel::AROUND, shell::Shell, ui};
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
    fn shown(&mut self, _: &mut Window, cx: &mut App) {
        self.view.update(cx, |view, _| view.shown());
    }

    fn hidden(&mut self, _: &mut Window, cx: &mut App) {
        self.view.update(cx, |view, _| view.hidden());
    }

    fn render(&mut self, _: &RenderCardCtx<'_>, _: &mut Window, _: &mut App) -> AnyElement {
        let body = div()
            .max_w(px(560.))
            .px(px(AROUND))
            .pb(px(AROUND))
            .child(self.view.clone());
        ui::vertical_scroll("automation-card-scroll", &self.scroll, body)
            .size_full()
            .into_any_element()
    }

    fn reconnected(&mut self, _: &mut Window, cx: &mut App) {
        self.view.read(cx).asks_again();
    }
}
