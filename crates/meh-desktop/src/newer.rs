use crate::carried::Carried;
use meh_link::{api::Index, release::Version};
use meh_proto::id::DeviceId;

pub fn that_fits<'a>(index: &Index, id: DeviceId, carried: &'a [Carried]) -> Option<&'a Carried> {
    let info = index
        .workers
        .get(&id)
        .filter(|_| index.device(id).is_online())?;
    let running = info.update.build.as_ref()?;
    let own: Version = info.update.release.parse().ok()?;
    let mut carried = carried.iter();
    carried.find(|it| it.build.fits(running, own).is_ok())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use meh_link::{
        api::{UpdateThere, WorkerInfo},
        build::{Build, Running},
    };

    pub fn carries(version: &str) -> Carried {
        Carried {
            path: "mehd-linux-x64".into(),
            build: Build {
                file: "mehd-linux-x64".into(),
                version: version.into(),
                sum: format!("sum of {version}"),
                size: 7,
                proof: None,
            },
        }
    }

    #[test]
    fn only_a_newer_one_or_another_of_the_same_number_fits_a_gateway_thats_there() {
        let mut bench = Bench::new();
        let first = bench.first;
        let fits = |bench: &Bench, version| {
            let carried = [carries(version)];
            that_fits(&bench.index, first, &carried).is_some()
        };
        assert!(!fits(&bench, "0.5.0-dev.142"), "it never said");
        bench.takes(first, "0.5.0-dev.141", true);
        assert!(fits(&bench, "0.5.0-dev.142"));
        assert!(fits(&bench, "0.5.0-dev.141+abc.changed"));
        assert!(!fits(&bench, "0.5.0-dev.141"));
        assert!(!fits(&bench, "0.5.0-dev.140"));
        bench.at(first).online = false;
        assert!(!fits(&bench, "0.5.0-dev.142"));

        bench.takes(first, "0.4.3", false);
        bench.at(first).online = true;
        assert!(!fits(&bench, "0.4.4"), "nothing proves it");
    }

    pub struct Bench {
        pub index: Index,
        pub first: DeviceId,
        pub second: DeviceId,
    }

    impl Bench {
        pub fn new() -> Self {
            let (first, second) = (DeviceId::made_at(1), DeviceId::made_at(2));
            let info = || WorkerInfo {
                online: true,
                update: UpdateThere {
                    release: "0.4.3".into(),
                    ..UpdateThere::default()
                },
                ..WorkerInfo::default()
            };
            let index = Index {
                workers: [(first, info()), (second, info())].into(),
                ..Index::default()
            };
            Self {
                index,
                first,
                second,
            }
        }

        pub fn at(&mut self, id: DeviceId) -> &mut WorkerInfo {
            self.index.workers.get_mut(&id).unwrap()
        }

        pub fn takes(&mut self, id: DeviceId, release: &str, takes_any: bool) {
            let info = self.at(id);
            info.update.release = release.into();
            info.update.build = Some(Running {
                file: "mehd-linux-x64".into(),
                sum: format!("sum of {release}"),
                takes_any,
                unpacks: true,
            });
        }
    }
}
