use super::{
    door::{Keeper, Lodger},
    room::Room,
    starting::{Grounds, InRoom},
};
use crate::{
    adapter::Reply,
    habitat::{LivesIn, Worktree, measured},
    runner::everywhere::{ItsRoom, Rooms},
};
use meh_proto::id::ThreadId;
use std::{
    collections::HashMap,
    fs,
    sync::{Arc, Mutex},
};

pub trait Lodgers: Send + Sync {
    fn lives_in(&self, thread: ThreadId) -> Result<Option<(Worktree, LivesIn)>, String>;
}

pub trait Landlord: Keeper {
    fn lodger(&self, thread: ThreadId) -> Result<Lodger, String>;
}

pub struct OnDevice {
    grounds: Arc<Grounds>,
    lodgers: Arc<dyn Lodgers>,
    known: Mutex<HashMap<ThreadId, Option<Arc<InRoom>>>>,
}

impl OnDevice {
    pub fn new(grounds: Grounds, lodgers: Arc<dyn Lodgers>) -> Self {
        Self {
            grounds: Arc::new(grounds),
            lodgers,
            known: Mutex::default(),
        }
    }

    fn place_of(&self, thread: ThreadId) -> Result<Option<Arc<InRoom>>, String> {
        if let Some(known) = self.known.lock().unwrap().get(&thread) {
            return Ok(known.clone());
        }
        let Some((tree, lives_in)) = self.lodgers.lives_in(thread)? else {
            return match Room::of(&self.grounds.home.rooms(), thread).is_made() {
                true => Err("a sandbox has no thread".to_owned()),
                false => Ok(None),
            };
        };
        let place = match lives_in {
            LivesIn::Host => None,
            LivesIn::Sandbox(lodging) => {
                let (grounds, work) = (self.grounds.clone(), measured(&tree));
                Some(Arc::new(InRoom::new(grounds, thread, lodging.room, work)))
            }
        };
        let mut known = self.known.lock().unwrap();
        Ok(known.entry(thread).or_insert(place).clone())
    }
}

impl Rooms for OnDevice {
    fn check(&self) -> Reply<'_, ()> {
        self.grounds.wall.check()
    }

    fn made(&self) -> Vec<ThreadId> {
        let all = fs::read_dir(self.grounds.home.rooms())
            .into_iter()
            .flatten();
        let names = all.flatten().map(|entry| entry.file_name());
        names
            .filter_map(|name| name.to_str()?.parse().ok())
            .collect()
    }

    fn room_of(&self, thread: ThreadId) -> Result<Option<Arc<dyn ItsRoom>>, String> {
        let place = self.place_of(thread)?;
        Ok(place.map(|room| room as Arc<dyn ItsRoom>))
    }
}
