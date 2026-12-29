use crate::app_state::Status;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Asking,
    LetIn,
    CutOff,
}

impl Stage {
    pub fn is_let_in(self) -> bool {
        self != Self::Asking
    }

    pub fn with(self, status: &Status) -> Self {
        match status {
            _ if !self.is_let_in() => self,
            Status::Offline(_) => Self::CutOff,
            Status::Refused(_) | Status::Suspended => Self::Asking,
            Status::Connecting | Status::Online | Status::TooOld => self,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gateway_that_goes_away_leaves_a_way_out_until_its_back() {
        let gone = Status::Offline("it's off".into());
        let cut_off = Stage::LetIn.with(&Status::Connecting).with(&gone);
        assert_eq!(cut_off, Stage::CutOff);
        assert_eq!(cut_off.with(&Status::Connecting), Stage::CutOff);
        assert!(cut_off.with(&Status::Online).is_let_in());
    }

    #[test]
    fn one_that_refuses_the_app_can_be_asked_again() {
        let refused = Status::Refused("it was removed".into());
        assert_eq!(Stage::LetIn.with(&refused), Stage::Asking);
        assert_eq!(Stage::CutOff.with(&refused), Stage::Asking);
    }

    #[test]
    fn the_gateway_before_doesnt_count_while_asking_for_another() {
        for status in [Status::Offline("gone".into()), Status::Online] {
            assert_eq!(Stage::Asking.with(&status), Stage::Asking);
        }
    }
}
