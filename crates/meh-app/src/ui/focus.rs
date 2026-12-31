use gpui_kit::*;
use meh_client::theme::Colours;

pub trait Ring: StatefulInteractiveElement + Styled + Sized {
    fn ring(self, color: impl Into<Hsla>) -> Self {
        let color = color.into();
        self.border_1()
            .border_color(transparent_black())
            .focus_visible(move |style| style.border_color(color))
    }

    fn hide_until_focused(self, ring: impl Into<Hsla>) -> Self {
        let ring = ring.into();
        self.opacity(0.)
            .focus_visible(move |style| style.opacity(1.).border_color(ring))
    }

    fn ring_outside(self, look: &Colours<Rgba>) -> Self {
        let edge = |color: Rgba, spread: f32| {
            BoxShadow::new(px(0.), px(0.), color.into()).spread_radius(px(spread))
        };
        let ring = vec![edge(look.focus, 3.), edge(look.ink, 1.5)];
        self.focus_visible(move |style| style.shadow(ring))
    }
}

impl Ring for Stateful<Div> {}

pub trait Lit: InteractiveElement + Styled + Sized {
    fn lit(self, chosen: Option<Rgba>, pointed: Rgba) -> Self {
        match chosen {
            Some(chosen) => self.bg(chosen),
            None => self.hover(|style| style.bg(pointed)),
        }
    }
}

impl Lit for Stateful<Div> {}
