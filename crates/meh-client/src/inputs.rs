use meh_link::api::{Input, MouseIs};

const MOST_WAITING: usize = 200;

#[derive(Default)]
pub struct Inputs {
    waiting: Vec<Input>,
    is_sending: bool,
}

impl Inputs {
    pub fn add(&mut self, input: Input) {
        add(&mut self.waiting, input);
    }

    pub fn next_to_send(&mut self) -> Option<Vec<Input>> {
        if self.is_sending || self.waiting.is_empty() {
            return None;
        }
        self.is_sending = true;
        Some(std::mem::take(&mut self.waiting))
    }

    pub fn arrived(&mut self, is_there: bool) {
        self.is_sending = false;
        if !is_there {
            self.waiting.clear();
        }
    }
}

pub fn points(inputs: &[Input]) -> bool {
    let is_one = |input: &Input| matches!(input, Input::Point { .. });
    inputs.iter().any(is_one)
}

fn add(waiting: &mut Vec<Input>, input: Input) {
    let is_a_move = |input: &Input| {
        matches!(
            input,
            Input::Mouse {
                is: MouseIs::Moved,
                ..
            }
        )
    };
    let has_room = waiting.len() < MOST_WAITING;
    match (waiting.last_mut(), input) {
        (Some(last), input) if is_a_move(last) && is_a_move(&input) => *last = input,
        (
            Some(Input::Wheel {
                dx, dy, held: was, ..
            }),
            Input::Wheel {
                dx: more_x,
                dy: more_y,
                held,
                ..
            },
        ) if *was == held => {
            *dx += more_x;
            *dy += more_y;
        }
        (_, input) if has_room => waiting.push(input),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::Held;

    fn moved(x: f32) -> Input {
        Input::Mouse {
            is: MouseIs::Moved,
            x,
            y: 0.,
            button: None,
            clicks: 0,
            held: Held::default(),
        }
    }

    fn typed(text: &str) -> Input {
        Input::Text {
            text: text.to_owned(),
        }
    }

    #[test]
    fn what_a_slow_line_has_not_sent_is_put_together() {
        let wheel = |dy: f32| Input::Wheel {
            x: 1.,
            y: 1.,
            dx: 0.,
            dy,
            held: Held::default(),
        };
        let key = typed("a");
        let mut waiting = vec![];
        for input in [
            moved(1.),
            moved(2.),
            key.clone(),
            wheel(3.),
            wheel(4.),
            moved(5.),
        ] {
            add(&mut waiting, input);
        }
        assert_eq!(waiting, [moved(2.), key, wheel(7.), moved(5.)]);
    }

    #[test]
    fn what_comes_meanwhile_waits_and_is_dropped_if_nothing_arrives() {
        let mut inputs = Inputs::default();
        inputs.add(typed("a"));
        assert_eq!(inputs.next_to_send(), Some(vec![typed("a")]));
        inputs.add(typed("b"));
        assert_eq!(inputs.next_to_send(), None);
        inputs.arrived(true);
        assert_eq!(inputs.next_to_send(), Some(vec![typed("b")]));
        inputs.add(typed("c"));
        inputs.arrived(false);
        assert_eq!(inputs.next_to_send(), None);
    }
}
