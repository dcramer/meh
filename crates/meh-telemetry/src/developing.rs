use crate::Receiver;
use sentry::Transport;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(crate) struct Developing(Mutex<Option<Open>>);

struct Open {
    address: String,
    receiver: Receiver,
    transport: Arc<dyn Transport>,
}

impl Developing {
    pub fn to(&self) -> Option<(Receiver, Arc<dyn Transport>)> {
        self.at(address())
    }

    fn at(&self, address: Option<String>) -> Option<(Receiver, Arc<dyn Transport>)> {
        let mut open = self.0.lock().ok()?;
        if open.as_ref().map(|open| &open.address) != address.as_ref() {
            *open = address.and_then(Open::new);
        }
        let open = open.as_ref()?;
        Some((open.receiver.clone(), open.transport.clone()))
    }
}

impl Open {
    fn new(address: String) -> Option<Self> {
        let receiver = Receiver::own(&address).filter(Receiver::is_here)?;
        let transport = receiver.transport()?;
        Some(Self {
            address,
            receiver,
            transport,
        })
    }
}

#[cfg(debug_assertions)]
pub(crate) fn address() -> Option<String> {
    const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/traces-to");
    let own = std::fs::read_to_string(FILE).ok();
    let address = own.or_else(|| std::env::var("MEH_TRACES_TO").ok())?;
    let address = address.trim();
    (!address.is_empty()).then(|| address.to_owned())
}

#[cfg(not(debug_assertions))]
pub(crate) fn address() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_follows_the_address_and_never_leaves_this_device() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let developing = Developing::default();
        let to = |address: &str| {
            let (receiver, _) = developing.at(Some(address.into()))?;
            Some((receiver.dsn().port(), receiver.is_full()))
        };
        let session = "http://key@127.0.0.1:8970/stream/01a2/0";
        assert_eq!(to(session), Some((8970, true)));
        assert_eq!(to("http://key@localhost:8971/1"), Some((8971, true)));
        assert_eq!(to("https://key@example.com/1"), None);
        assert_eq!(to("nonsense"), None);
        assert!(developing.at(None).is_none());
    }
}
