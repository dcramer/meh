use super::{Gateway, together::devices};
use meh_link::{pairing::DeviceKind, release::Version};
use meh_proto::id::DeviceId;

pub(super) struct OpenApp {
    gateway: Gateway,
    app: DeviceId,
}

impl Drop for OpenApp {
    fn drop(&mut self) {
        devices::app_closed(&mut self.gateway.core(), self.app);
    }
}

impl Gateway {
    pub(super) fn app_opened(
        &self,
        app: DeviceId,
        release: Option<Version>,
        system: String,
    ) -> Option<OpenApp> {
        let mut core = self.core();
        let device = core.index.state.devices.get(&app)?;
        if device.kind == DeviceKind::Computer {
            return None;
        }
        let release = release.map_or_else(String::new, |release| release.to_string());
        devices::app_opened(&mut core, app, release, system);
        Some(OpenApp {
            gateway: self.clone(),
            app,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::bench::Bench;
    use crate::gateway::changes::Op;
    use meh_link::{keys::DeviceKey, pairing::Introduction};

    #[test]
    fn an_app_with_two_connections_is_online_until_both_are_gone() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let app = DeviceId::made_at(3);
        let device = Introduction {
            id: app,
            key: DeviceKey::generate().public(),
            name: "laptop".into(),
            kind: DeviceKind::App,
        };
        gateway.set(Op::Device { device }).unwrap();
        let opens = || gateway.app_opened(app, None, "linux".into()).unwrap();
        let is_online = || gateway.index().apps[&app].online;
        let (first, again) = (opens(), opens());
        drop(first);
        assert!(is_online());
        drop(again);
        assert!(!is_online());
    }
}
