use crate::{motion, theme::look};
use gpui_kit::*;

const BARS: usize = 4;
const SHORTEST: f32 = 3.;
const LONGEST: f32 = 14.;

#[derive(Default)]
pub struct Meter {
    last: [f32; BARS],
}

impl Meter {
    pub fn clear(&mut self) {
        self.last = [0.; BARS];
    }

    pub fn show(&mut self, level: f32, cx: &mut Context<Self>) {
        self.last.rotate_left(1);
        self.last[BARS - 1] = level;
        cx.notify();
    }
}

impl Render for Meter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colour = look(cx).text;
        let bars = self.last.iter().enumerate().map(|(nth, level)| {
            let bar = div().w(px(2.)).rounded(px(1.)).bg(colour);
            let tall = SHORTEST + (LONGEST - SHORTEST) * level;
            motion::follow(bar, ("bar", nth), tall, |bar, tall| bar.h(px(tall)), cx)
        });
        let bars: Vec<_> = bars.collect();
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(2.))
            .children(bars)
    }
}
