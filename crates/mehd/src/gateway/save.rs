use super::{
    Core, Result,
    base::{Board, Keep, Tx},
    components::{agents, connectors, usage},
};
use crate::aside::aside;
use meh_link::{
    api::{Index, News},
    shared,
};

pub struct Components {
    pub(super) agents: agents::State,
    pub(super) connectors: connectors::State,
    pub(super) usage: usage::Book,
}

pub trait Part: Sized + 'static {
    fn of(all: &Components) -> &Self;
    fn of_mut(all: &mut Components) -> &mut Self;
}

impl Part for agents::State {
    fn of(all: &Components) -> &Self {
        &all.agents
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.agents
    }
}

impl Part for connectors::State {
    fn of(all: &Components) -> &Self {
        &all.connectors
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.connectors
    }
}

impl Part for usage::Book {
    fn of(all: &Components) -> &Self {
        &all.usage
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.usage
    }
}

type Later = Box<dyn FnOnce(&mut Components)>;

pub struct Step<'a> {
    index: &'a Index,
    parts: &'a Components,
    tx: Tx<'a>,
    later: Vec<Later>,
    news: Vec<News>,
}

impl<'a> Step<'a> {
    pub fn index(&self) -> &'a Index {
        self.index
    }

    pub fn settings(&self) -> &shared::State {
        &self.index.state
    }

    pub fn parts(&self) -> &'a Components {
        self.parts
    }

    pub fn mine<P: Part>(&self) -> &'a P {
        P::of(self.parts)
    }

    pub fn change<P: Part>(&mut self, change: impl FnOnce(&mut P) + 'static) {
        let later = |all: &mut Components| change(P::of_mut(all));
        self.later.push(Box::new(later));
    }

    pub fn tx(&self) -> &Tx<'a> {
        &self.tx
    }

    pub fn show(&mut self, news: News) {
        self.news.push(news);
    }
}

pub struct View<'a> {
    board: &'a mut Board,
    parts: &'a mut Components,
}

impl View<'_> {
    pub fn index(&self) -> &Index {
        self.board
    }

    pub fn parts(&self) -> &Components {
        self.parts
    }

    pub fn mine<P: Part>(&self) -> &P {
        P::of(self.parts)
    }

    pub fn show(&mut self, news: News) {
        self.board.show(news);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum While {
    ItsTheGateway,
    ItMoves,
}

impl Core {
    pub(super) fn save<T>(
        &mut self,
        during: While,
        keep: Keep,
        work: impl FnOnce(&mut Step) -> Result<T>,
    ) -> Result<T> {
        if during == While::ItsTheGateway {
            self.access.is_the_gateway()?;
        }
        let Self {
            store,
            index,
            parts,
            ..
        } = self;
        let (answer, later, news) = aside(|| {
            let mut step = Step {
                index,
                parts,
                tx: store.begin(keep)?,
                later: vec![],
                news: vec![],
            };
            let answer = work(&mut step)?;
            let Step {
                tx, later, news, ..
            } = step;
            tx.commit().map_err(super::StoreError::from)?;
            Result::Ok((answer, later, news))
        })?;
        later.into_iter().for_each(|change| change(parts));
        news.into_iter().for_each(|news| index.show(news));
        Ok(answer)
    }

    pub fn view(&mut self) -> View<'_> {
        View {
            board: &mut self.index,
            parts: &mut self.parts,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::{
        Gateway, GatewayError,
        bench::{Bench, Everything, allow_writes},
        shared::access::Moving,
        together::{removal, reports},
    };
    use meh_link::{
        answer::Failure,
        api::agents::ModelsSaid,
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
        shared::Op,
    };
    use meh_proto::{
        id::{DeviceId, ProfileId},
        profile::{Account, Harness, Model},
    };
    use std::collections::BTreeMap;

    struct Office {
        bench: Bench,
        workers: [DeviceId; 2],
        profiles: [ProfileId; 2],
    }

    fn only(model: &str) -> ModelsSaid {
        ModelsSaid {
            agent: "1.0.0".into(),
            models: vec![Model {
                id: model.into(),
                name: model.into(),
                description: String::new(),
                efforts: vec![],
                default_effort: None,
                is_default: true,
                is_older: false,
            }],
        }
    }

    impl Office {
        fn new() -> Self {
            let bench = Bench::new();
            let workers = [2, 3].map(|at| {
                let id = DeviceId::made_at(at);
                let device = Introduction {
                    id,
                    key: DeviceKey::generate().public(),
                    name: format!("gpu-0{at}"),
                    kind: DeviceKind::Computer,
                };
                bench.gateway.set(Op::Device { device }).unwrap();
                bench.gateway.link(id);
                id
            });
            let profiles = ["dana@acme.dev", "kim@acme.dev"].map(|email| {
                let id = ProfileId::made_at(1);
                let account = Account::Subscription {
                    email: Some(email.into()),
                    plan: None,
                };
                let harness = Harness::Codex;
                let profile = Op::Profile {
                    id,
                    harness,
                    account,
                };
                bench.gateway.set(profile).unwrap();
                id
            });
            let office = Self {
                bench,
                workers,
                profiles,
            };
            for worker in office.workers {
                office.says(worker, "old", &office.profiles).unwrap();
            }
            office
        }

        fn gateway(&self) -> &Gateway {
            &self.bench.gateway
        }

        fn says(&self, worker: DeviceId, model: &str, profiles: &[ProfileId]) -> Result<()> {
            let said = profiles.iter().map(|id| (*id, only(model)));
            reports::models(&mut self.gateway().core(), worker, said.collect(), 5)
        }

        fn leaves_nothing(&self, before: &Everything, does: impl FnOnce() -> Result<()>) -> bool {
            let (_, mut news) = self.gateway().core().index.follow();
            if does().is_ok() {
                return false;
            }
            assert_eq!(self.bench.everything(), *before);
            assert!(news.try_recv().is_err(), "nobody hears of it");
            true
        }

        fn refused_at_each_write(&self, does: impl Fn() -> Result<()>) -> usize {
            let before = self.bench.everything();
            let refused = (1..).take_while(|number| {
                let database = self.bench.refuse_write(*number);
                let is_refused = self.leaves_nothing(&before, &does);
                allow_writes(&database);
                is_refused
            });
            let refused = refused.count();
            assert_ne!(self.bench.everything(), before);
            let again = self.bench.opened_again().index().models;
            assert_eq!(again, self.gateway().index().models);
            refused
        }
    }

    #[test]
    fn a_refused_write_leaves_nothing_in_memory_on_disk_or_in_the_news() {
        let office = Office::new();
        let ([worker, other], [profile, gone]) = (office.workers, office.profiles);
        let both = || {
            office
                .gateway()
                .core()
                .save(While::ItsTheGateway, Keep::ForSure, |step| {
                    agents::models_said(step, worker, [(profile, only("new"))].into(), 9)?;
                    step.tx()
                        .execute("INSERT INTO audit VALUES (9, 9, 'x', 'said')", [])
                        .map_err(crate::gateway::StoreError::from)?;
                    Ok(())
                })
        };
        assert_eq!(office.refused_at_each_write(both), 3);
        let models = office.gateway().index().models;
        assert!(!models[&gone].said_by.contains(&worker));

        let removes = || {
            let mut core = office.gateway().core();
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                removal::forget(step, &[other], &[gone], &step.index().state)
            })
        };
        assert_eq!(office.refused_at_each_write(removes), 2);
        let models = office.gateway().index().models;
        assert_eq!(models.keys().collect::<Vec<_>>(), [&profile]);
        assert_eq!(models[&profile].said_by, [worker].into());
    }

    #[test]
    fn nothing_people_ask_for_is_saved_while_the_gateway_moves() {
        let office = Office::new();
        let [worker, _] = office.workers;
        let before = office.bench.everything();
        let moves = |moving| office.gateway().core().access.moves(moving);
        let asked_for = || {
            let mut core = office.gateway().core();
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                agents::models_said(step, worker, BTreeMap::new(), 9)
            })
        };
        for moving in [
            Moving::Taking,
            Moving::From(worker),
            Moving::To("desk".into()),
        ] {
            moves(moving);
            assert!(office.leaves_nothing(&before, asked_for));
            assert!(matches!(asked_for(), Err(GatewayError::Moving(_))));
        }
        office.says(worker, "new", &office.profiles).unwrap();
        assert_ne!(office.bench.everything(), before, "what's reported is kept");
        moves(Moving::No);
        asked_for().unwrap();
    }

    #[test]
    fn removing_a_device_and_a_profile_is_all_or_nothing() {
        let mut office = Office::new();
        let gone = [
            Op::DeviceGone {
                id: office.workers[0],
            },
            Op::DeviceGone {
                id: office.workers[1],
            },
            Op::ProfileGone {
                id: office.profiles[0],
            },
        ];
        let gone = gone.map(|op| office.bench.sign(op, crate::now_ms()));
        let removes = || {
            let gateway = office.gateway();
            gateway.change(gateway.id(), &gone).map(drop)
        };
        let lists = office.workers.len() * office.profiles.len();
        assert_eq!(office.refused_at_each_write(removes), gone.len() + lists);
        assert!(office.gateway().index().models.is_empty());
    }

    #[test]
    fn what_is_refused_after_its_writes_or_as_its_kept_leaves_nothing_either() {
        let office = Office::new();
        let before = office.bench.everything();
        let [worker, _] = office.workers;
        let then = |ends: fn(&mut Step) -> Result<()>| {
            office
                .gateway()
                .core()
                .save(While::ItsTheGateway, Keep::Soon, |step| {
                    agents::models_said(step, worker, BTreeMap::new(), 9)?;
                    ends(step)
                })
        };
        let changed_its_mind = || then(|_| Err(Failure::from("no").into()));
        assert!(office.leaves_nothing(&before, changed_its_mind));
        let cant_be_kept = || {
            then(|step| {
                let owed = "CREATE TABLE owed (to_whom INTEGER REFERENCES owed (id)
                                DEFERRABLE INITIALLY DEFERRED, id INTEGER PRIMARY KEY);
                            INSERT INTO owed VALUES (7, 1);";
                step.tx()
                    .execute_batch(owed)
                    .expect("only keeping it is refused");
                Ok(())
            })
        };
        let refused = |error: &GatewayError| error.to_string().contains("FOREIGN KEY");
        let mut why = None;
        assert!(office.leaves_nothing(&before, || {
            cant_be_kept().inspect_err(|error| why = Some(refused(error)))
        }));
        assert_eq!(why, Some(true));
        then(|_| Ok(())).unwrap();
        assert_ne!(office.bench.everything(), before);
    }
}
