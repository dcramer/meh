use meh_link::api::{Input, MouseIs};

type Size = (u32, u32);

#[derive(Default)]
pub struct PointerState {
    showing: Option<Size>,
    pressed: Vec<Input>,
}

fn let_go_of(pressed: &Input) -> Input {
    let mut up = pressed.clone();
    if let Input::Mouse { is, .. } = &mut up {
        *is = MouseIs::Up;
    }
    up
}

fn button_of(input: &Input) -> Option<meh_link::api::MouseButton> {
    match input {
        Input::Mouse { button, .. } => *button,
        _ => None,
    }
}

impl PointerState {
    pub fn now_shows(&mut self, size: Size) {
        self.showing = Some(size);
    }

    pub fn as_it_lands(&mut self, mut input: Input) -> Option<Input> {
        let (Input::Mouse { on, .. } | Input::Wheel { on, .. }) = &mut input else {
            return Some(input);
        };
        let made_on = on.take();
        let is_elsewhere = made_on.is_some() && self.showing.is_some() && made_on != self.showing;
        let Input::Mouse { is, x, y, .. } = &input else {
            return (!is_elsewhere).then_some(input);
        };
        let which = button_of(&input);
        let held = self.pressed.iter().position(|it| button_of(it) == which);
        match is {
            MouseIs::Up => {
                let last = self.pressed.remove(held?);
                Some(if is_elsewhere {
                    self.nearest(last)
                } else {
                    input
                })
            }
            _ if is_elsewhere => None,
            MouseIs::Down => {
                let up = let_go_of(&input);
                match held {
                    Some(at) => self.pressed[at] = up,
                    None => self.pressed.push(up),
                }
                Some(input)
            }
            MouseIs::Moved => {
                for up in &mut self.pressed {
                    if let Input::Mouse {
                        x: at_x, y: at_y, ..
                    } = up
                    {
                        (*at_x, *at_y) = (*x, *y);
                    }
                }
                Some(input)
            }
        }
    }

    pub fn let_go(&mut self) -> Vec<Input> {
        let all = std::mem::take(&mut self.pressed);
        all.into_iter().map(|up| self.nearest(up)).collect()
    }

    fn nearest(&self, mut input: Input) -> Input {
        if let (Input::Mouse { x, y, .. }, Some((width, height))) = (&mut input, self.showing) {
            *x = x.min(width.saturating_sub(1) as f32);
            *y = y.min(height.saturating_sub(1) as f32);
        }
        input
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::{Held, MouseButton};

    const UPRIGHT: Size = (400, 800);
    const WIDE: Size = (800, 400);

    fn mouse(is: MouseIs, (x, y): (f32, f32), on: Option<Size>) -> Input {
        Input::Mouse {
            is,
            x,
            y,
            button: Some(MouseButton::Left),
            clicks: 1,
            held: Held::default(),
            on,
        }
    }

    fn showing(size: Size) -> PointerState {
        let mut hands = PointerState::default();
        hands.now_shows(size);
        hands
    }

    #[test]
    fn a_click_on_what_has_turned_since_lands_nowhere() {
        let mut hands = showing(UPRIGHT);
        let down = |on| mouse(MouseIs::Down, (300., 700.), on);
        let up = |on| mouse(MouseIs::Up, (300., 700.), on);
        assert_eq!(hands.as_it_lands(down(Some(UPRIGHT))), Some(down(None)));
        assert_eq!(hands.as_it_lands(up(Some(UPRIGHT))), Some(up(None)));
        hands.now_shows(WIDE);
        assert_eq!(hands.as_it_lands(down(Some(UPRIGHT))), None);
        assert_eq!(hands.as_it_lands(up(Some(UPRIGHT))), None);
        assert_eq!(hands.as_it_lands(down(None)), Some(down(None)));
    }

    #[test]
    fn what_is_held_while_it_turns_is_let_go_of_on_the_screen() {
        let mut hands = showing(UPRIGHT);
        hands.as_it_lands(mouse(MouseIs::Down, (10., 10.), Some(UPRIGHT)));
        hands.as_it_lands(mouse(MouseIs::Moved, (300., 700.), Some(UPRIGHT)));
        hands.now_shows(WIDE);
        let moved = mouse(MouseIs::Moved, (310., 710.), Some(UPRIGHT));
        assert_eq!(hands.as_it_lands(moved), None);
        let up = hands.as_it_lands(mouse(MouseIs::Up, (310., 710.), Some(UPRIGHT)));
        assert_eq!(up, Some(mouse(MouseIs::Up, (300., 399.), None)));
    }

    #[test]
    fn what_nobody_lets_go_of_can_be_let_go_of_once() {
        let mut hands = showing(UPRIGHT);
        hands.as_it_lands(mouse(MouseIs::Down, (10., 20.), None));
        assert_eq!(hands.let_go(), [mouse(MouseIs::Up, (10., 20.), None)]);
        assert_eq!(hands.let_go(), []);
        let late = mouse(MouseIs::Up, (10., 20.), None);
        assert_eq!(hands.as_it_lands(late), None);
    }

    #[test]
    fn scrolling_and_typing_need_no_button() {
        let mut hands = showing(WIDE);
        let wheel = |on| Input::Wheel {
            x: 1.,
            y: 1.,
            dx: 0.,
            dy: 9.,
            held: Held::default(),
            on,
        };
        assert_eq!(hands.as_it_lands(wheel(Some(WIDE))), Some(wheel(None)));
        assert_eq!(hands.as_it_lands(wheel(Some(UPRIGHT))), None);
        let typed = Input::Text { text: "a".into() };
        assert_eq!(hands.as_it_lands(typed.clone()), Some(typed));
    }
}
