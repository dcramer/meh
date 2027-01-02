use crate::ui_inspector;
use gpui_kit::*;

pub(crate) struct Computed<I, C> {
    inputs: I,
    content: C,
}

impl<I, C> Computed<I, C> {
    pub(crate) fn new(inputs: I, content: C) -> Self {
        Self { inputs, content }
    }

    pub(crate) fn inputs(&self) -> &I {
        &self.inputs
    }

    pub(crate) fn content(&self) -> &C {
        &self.content
    }
}

pub(crate) trait ComputedView: Render + Sized {
    type Inputs: PartialEq + 'static;
    type Content: PartialEq + 'static;

    fn computed(&mut self) -> &mut Computed<Self::Inputs, Self::Content>;
    fn compute(&mut self, cx: &App) -> Self::Content;

    fn set_inputs(&mut self, inputs: Self::Inputs, cx: &mut Context<Self>) {
        let computed = self.computed();
        if computed.inputs != inputs {
            computed.inputs = inputs;
            self.refresh(cx);
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let content = self.compute(cx);
        let computed = self.computed();
        if computed.content != content {
            computed.content = content;
            cx.notify();
        }
    }
}

pub(crate) fn reused<V: Render>(
    view: &Entity<V>,
    style: StyleRefinement,
    window: &Window,
) -> AnyElement {
    let is_read_aloud = window.is_a11y_active();
    if is_read_aloud || ui_inspector::wanted() {
        let mut frame = div();
        *frame.style() = style;
        return frame.child(view.clone()).into_any_element();
    }
    AnyView::from(view.clone()).cached(style).into_any_element()
}
