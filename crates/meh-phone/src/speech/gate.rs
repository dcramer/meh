use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

#[derive(Default)]
pub struct Gate {
    stands: Mutex<Stands>,
    changed: Condvar,
}

#[derive(Default)]
struct Stands {
    is_shut: bool,
    times_shut: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Through(usize);

impl Gate {
    pub fn shut(&self) {
        let mut stands = self.stands();
        stands.times_shut += usize::from(!stands.is_shut);
        stands.is_shut = true;
    }

    pub fn open(&self) {
        self.stands().is_shut = false;
        self.changed.notify_all();
    }

    pub fn look_again(&self) {
        drop(self.stands());
        self.changed.notify_all();
    }

    pub fn is_open(&self) -> bool {
        !self.stands().is_shut
    }

    pub fn stayed_open(&self, since: &Through) -> bool {
        let stands = self.stands();
        !stands.is_shut && stands.times_shut == since.0
    }

    pub fn go_through(&self, gives_up: impl Fn() -> bool) -> Option<Through> {
        let stands = self.stands();
        let stands = self
            .changed
            .wait_while(stands, |stands| stands.is_shut && !gives_up())
            .unwrap_or_else(PoisonError::into_inner);
        (!gives_up()).then_some(Through(stands.times_shut))
    }

    fn stands(&self) -> MutexGuard<'_, Stands> {
        self.stands.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_knows_when_it_was_shut_in_the_meantime() {
        let gate = Gate::default();
        let through = gate.go_through(|| false).unwrap();
        assert!(gate.stayed_open(&through));
        gate.shut();
        assert!(!gate.stayed_open(&through));
        gate.open();
        assert!(!gate.stayed_open(&through), "it was shut for a while");
    }

    #[test]
    fn who_gives_up_does_not_wait_for_it_to_open() {
        let gate = Gate::default();
        gate.shut();
        assert_eq!(gate.go_through(|| true), None);
    }
}
