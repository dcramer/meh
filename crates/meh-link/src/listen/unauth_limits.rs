use super::Encrypted;
use axum::{extract::connect_info::Connected, serve::IncomingStream};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv6Addr},
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub from_one_address: usize,
    pub from_everywhere: usize,
    pub time: Duration,
}

#[derive(Clone)]
pub struct UnauthLimiter(Arc<Inner>);

struct Inner {
    limits: Limits,
    here: Mutex<HashMap<IpAddr, usize>>,
}

struct Place {
    strangers: UnauthLimiter,
    from: IpAddr,
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut here = self.strangers.0.here.lock().unwrap();
        if let Some(count) = here.get_mut(&self.from) {
            *count -= 1;
            if *count == 0 {
                here.remove(&self.from);
            }
        }
    }
}

#[derive(Clone, Default)]
pub struct UnauthSlot(Arc<Mutex<Option<Place>>>);

impl UnauthSlot {
    pub fn is_known_now(&self) {
        drop(self.0.lock().unwrap().take());
    }

    pub(super) fn is_a_stranger(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }
}

impl Connected<IncomingStream<'_, Encrypted>> for UnauthSlot {
    fn connect_info(stream: IncomingStream<'_, Encrypted>) -> Self {
        stream.io().guest().clone()
    }
}

impl UnauthLimiter {
    pub fn new(limits: Limits) -> Self {
        let here = Mutex::default();
        Self(Arc::new(Inner { limits, here }))
    }

    pub(super) fn time(&self) -> Duration {
        self.0.limits.time
    }

    pub(super) fn let_wait(&self, from: IpAddr) -> Option<UnauthSlot> {
        let from = network(from);
        let limits = self.0.limits;
        let mut here = self.0.here.lock().unwrap();
        let everywhere: usize = here.values().sum();
        let count = here.get(&from).copied().unwrap_or_default();
        if everywhere >= limits.from_everywhere || count >= limits.from_one_address {
            return None;
        }
        here.insert(from, count + 1);
        let strangers = self.clone();
        Some(UnauthSlot(Arc::new(Mutex::new(Some(Place {
            strangers,
            from,
        })))))
    }
}

fn network(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(v6) => {
            let [a, b, c, d, ..] = v6.segments();
            Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0).into()
        }
        v4 @ IpAddr::V4(_) => v4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strangers() -> UnauthLimiter {
        UnauthLimiter::new(Limits {
            from_one_address: 2,
            from_everywhere: 3,
            time: Duration::from_secs(1),
        })
    }

    fn at(address: &str) -> IpAddr {
        address.parse().unwrap()
    }

    #[test]
    fn one_address_cant_take_the_places_of_others() {
        let strangers = strangers();
        let wait = |from: &str| strangers.let_wait(at(from));
        let (first, _second) = (wait("192.168.1.9").unwrap(), wait("192.168.1.9").unwrap());
        assert!(wait("192.168.1.9").is_none());
        assert!(wait("::ffff:192.168.1.9").is_none(), "that's the same one");
        let _other = wait("192.168.1.10").unwrap();
        assert!(wait("192.168.1.11").is_none(), "there's no room at all");
        drop(first);
        assert!(wait("192.168.1.11").is_some());
    }

    #[test]
    fn a_whole_ipv6_network_counts_as_one_address() {
        let strangers = strangers();
        let wait = |from: &str| strangers.let_wait(at(from));
        let _two = (wait("fd00::1").unwrap(), wait("fd00::2").unwrap());
        assert!(wait("fd00::3").is_none());
        assert!(wait("fd00:0:0:1::1").is_some());
    }

    #[test]
    fn who_is_let_in_makes_room_for_the_next() {
        let strangers = strangers();
        let wait = || strangers.let_wait(at("192.168.1.9"));
        let (first, _second) = (wait().unwrap(), wait().unwrap());
        assert!(first.is_a_stranger() && wait().is_none());
        first.clone().is_known_now();
        assert!(!first.is_a_stranger());
        assert!(wait().is_some());
        first.is_known_now();
    }
}
