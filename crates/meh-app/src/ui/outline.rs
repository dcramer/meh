use crate::theme::AppTheme;
use gpui_kit::*;

pub const OUTLINE: f32 = 1.;

pub trait Outlined: Styled + Sized {
    fn outlined(self, look: &AppTheme) -> Self {
        self.border(px(OUTLINE)).border_color(look.line)
    }
}

impl<E: Styled> Outlined for E {}
