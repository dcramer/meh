use meh_link::{api::Index, pairing::DeviceKind, shared::Where};
use meh_proto::id::DeviceId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Mac,
    Linux,
    Windows,
    Wsl,
}

impl System {
    pub const ALL: [Self; 4] = [Self::Mac, Self::Linux, Self::Windows, Self::Wsl];

    pub fn here() -> Option<Self> {
        Self::read(std::env::consts::OS)
    }

    pub fn of(index: &Index, device: DeviceId) -> Option<Self> {
        let worker = index.workers.get(&device);
        if worker.is_some_and(|info| info.wsl.is_some()) {
            return Some(Self::Wsl);
        }
        let worker = worker.map(|info| &info.system);
        let app = index.apps.get(&device).map(|info| &info.system);
        worker.or(app).and_then(|name| Self::read(name))
    }

    fn read(name: &str) -> Option<Self> {
        match name {
            "macos" => Some(Self::Mac),
            "linux" => Some(Self::Linux),
            "windows" => Some(Self::Windows),
            _ => None,
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Mac => "system-mac",
            Self::Linux => "system-linux",
            Self::Windows => "system-windows",
            Self::Wsl => "system-wsl",
        }
    }
}

pub fn device_icon(index: &Index, device: DeviceId, runs: Option<System>) -> &'static str {
    let kind = index.state.devices.get(&device).map(|device| device.kind);
    drawn(kind, runs)
}

pub fn place_icon(on: &Where, device: impl FnOnce(DeviceId) -> &'static str) -> &'static str {
    match on {
        Where::Anywhere => "globe",
        Where::Tag { .. } => "tag",
        Where::Computer { id } => device(*id),
    }
}

fn drawn(kind: Option<DeviceKind>, runs: Option<System>) -> &'static str {
    match (kind, runs) {
        (Some(DeviceKind::Phone), _) => "smartphone",
        (Some(DeviceKind::Script), _) => "terminal",
        (_, Some(runs)) => runs.icon(),
        (Some(DeviceKind::App), None) => crate::icons::COMPUTER,
        (_, None) => crate::icons::DEVICE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::{AppInfo, InWsl, WorkerInfo};

    #[test]
    fn a_device_has_the_system_it_said_it_runs() {
        let [worker, app, older, never_seen, in_wsl] = [1, 2, 3, 4, 5].map(DeviceId::made_at);
        let mut index = Index::default();
        let info = WorkerInfo {
            system: "macos".into(),
            ..WorkerInfo::default()
        };
        index.workers.insert(worker, info);
        let info = WorkerInfo {
            system: "linux".into(),
            wsl: Some(InWsl::default()),
            ..WorkerInfo::default()
        };
        index.workers.insert(in_wsl, info);
        let info = AppInfo {
            system: "windows".into(),
            ..AppInfo::default()
        };
        index.apps.insert(app, info);
        index.apps.insert(older, AppInfo::default());
        assert_eq!(System::of(&index, worker), Some(System::Mac));
        assert_eq!(System::of(&index, in_wsl), Some(System::Wsl));
        assert_eq!(System::of(&index, app), Some(System::Windows));
        assert_eq!(System::of(&index, older), None);
        assert_eq!(System::of(&index, never_seen), None);
    }

    #[test]
    fn a_device_is_drawn_as_what_it_is_then_as_what_it_runs() {
        let drawn = |kind, runs| drawn(Some(kind), runs);
        let mac = Some(System::Mac);
        assert_eq!(drawn(DeviceKind::Phone, mac), "smartphone");
        assert_eq!(drawn(DeviceKind::Script, mac), "terminal");
        assert_eq!(drawn(DeviceKind::Computer, mac), "system-mac");
        assert_eq!(drawn(DeviceKind::App, None), "laptop");
        assert_eq!(drawn(DeviceKind::Computer, None), "server");
    }
}
