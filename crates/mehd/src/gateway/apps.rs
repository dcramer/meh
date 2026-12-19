use super::{Core, Gateway, together::devices};
use crate::now_ms;
use meh_link::{
    api::{AppInfo, News},
    pairing::DeviceKind,
    release::Version,
};
use meh_proto::id::DeviceId;

pub(super) struct OpenApp {
    gateway: Gateway,
    app: DeviceId,
}

impl Drop for OpenApp {
    fn drop(&mut self) {
        self.gateway.app_closed(self.app);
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
        *core.open_apps.entry(app).or_default() += 1;
        devices::apps_are_open(&mut core.view(), true);
        let info = AppInfo {
            online: true,
            seen_ms: now_ms(),
            release: release.map_or_else(String::new, |release| release.to_string()),
            system,
        };
        self.set_app(&mut core, app, info);
        Some(OpenApp {
            gateway: self.clone(),
            app,
        })
    }

    fn app_closed(&self, app: DeviceId) {
        let mut core = self.core();
        let Some(open) = core.open_apps.get_mut(&app) else {
            return;
        };
        *open -= 1;
        if *open > 0 {
            return;
        }
        core.open_apps.remove(&app);
        let is_one_open = !core.open_apps.is_empty();
        devices::apps_are_open(&mut core.view(), is_one_open);
        if let Some(info) = core.index.apps.get(&app) {
            let info = AppInfo {
                online: false,
                seen_ms: now_ms(),
                ..info.clone()
            };
            self.set_app(&mut core, app, info);
        }
    }

    fn set_app(&self, core: &mut Core, app: DeviceId, info: AppInfo) {
        if let Err(error) = core.store.put_app(app, &info) {
            meh_telemetry::report!(error, "couldn't save when an app was seen");
        }
        core.index.show(News::App { app, info });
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
