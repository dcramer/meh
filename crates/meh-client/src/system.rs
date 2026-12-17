use meh_link::api::Index;
use meh_proto::id::DeviceId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Mac,
    Linux,
    Windows,
}

impl System {
    pub const ALL: [Self; 3] = [Self::Mac, Self::Linux, Self::Windows];

    pub fn here() -> Option<Self> {
        Self::read(std::env::consts::OS)
    }

    pub fn of(index: &Index, device: DeviceId) -> Option<Self> {
        let worker = index.workers.get(&device).map(|info| &info.system);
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::{AppInfo, WorkerInfo};

    #[test]
    fn a_device_has_the_system_it_said_it_runs() {
        let [worker, app, older, never_seen] = [1, 2, 3, 4].map(DeviceId::made_at);
        let mut index = Index::default();
        let info = WorkerInfo {
            system: "macos".into(),
            ..WorkerInfo::default()
        };
        index.workers.insert(worker, info);
        let info = AppInfo {
            system: "windows".into(),
            ..AppInfo::default()
        };
        index.apps.insert(app, info);
        index.apps.insert(older, AppInfo::default());
        assert_eq!(System::of(&index, worker), Some(System::Mac));
        assert_eq!(System::of(&index, app), Some(System::Windows));
        assert_eq!(System::of(&index, older), None);
        assert_eq!(System::of(&index, never_seen), None);
    }
}
