use super::{
    room::Room,
    starting::InRoom,
    wall::{Behind, Wall, toolchains},
};
use crate::{
    adapter::Reply,
    habitat::{LivesIn, Worktree, measured},
    home::Home,
    processes::Environment,
    runner::everywhere::{ItsRoom, Rooms},
    search_path,
};
use meh_proto::id::ThreadId;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const PLAIN_PATH: &str = "/usr/local/bin:/usr/bin:/bin";
const LANGUAGE: &str = "C.UTF-8";

pub trait Lodgers: Send + Sync {
    fn lives_in(&self, thread: ThreadId) -> Result<Option<(Worktree, LivesIn)>, String>;
}

pub struct OnDevice {
    home: Home,
    person: PathBuf,
    program: PathBuf,
    wall: Arc<dyn Wall>,
    lodgers: Arc<dyn Lodgers>,
    known: Mutex<HashMap<ThreadId, Option<ItsPlace>>>,
}

#[derive(Clone)]
struct ItsPlace {
    room: Room,
    work: PathBuf,
}

fn environment(room: &Room) -> Environment {
    let own = |path: &Path| path.display().to_string();
    let path = search_path::latest().map_or_else(|| PLAIN_PATH.to_owned(), |(_, path)| path);
    let all = [
        ("PATH", path),
        ("HOME", own(&room.home())),
        ("TMPDIR", own(&room.temporary())),
        ("XDG_CACHE_HOME", own(&room.cache())),
        ("LANG", LANGUAGE.to_owned()),
    ];
    all.map(|(name, value)| (name.to_owned(), value)).into()
}

impl OnDevice {
    pub fn new(
        home: Home,
        person: PathBuf,
        program: PathBuf,
        wall: Arc<dyn Wall>,
        lodgers: Arc<dyn Lodgers>,
    ) -> Self {
        Self {
            home,
            person,
            program,
            wall,
            lodgers,
            known: Mutex::default(),
        }
    }

    fn place_of(&self, thread: ThreadId) -> Result<Option<ItsPlace>, String> {
        if let Some(known) = self.known.lock().unwrap().get(&thread) {
            return Ok(known.clone());
        }
        let Some((tree, lives_in)) = self.lodgers.lives_in(thread)? else {
            return match Room::of(&self.home.rooms(), thread).is_made() {
                true => Err("a sandbox has no thread".to_owned()),
                false => Ok(None),
            };
        };
        let place = match lives_in {
            LivesIn::Host => None,
            LivesIn::Sandbox(lodging) => Some(ItsPlace {
                room: lodging.room,
                work: measured(&tree),
            }),
        };
        self.known.lock().unwrap().insert(thread, place.clone());
        Ok(place)
    }

    fn behind(&self, room: &Room, work: PathBuf) -> Behind {
        let mut reads = toolchains(&self.person);
        reads.extend([
            self.program.clone(),
            self.home.0.join("agents"),
            self.home.stores(),
        ]);
        reads.retain(|path| path.exists());
        Behind {
            room: room.clone(),
            work,
            reads,
            writes: vec![],
            environment: environment(room),
        }
    }
}

impl Rooms for OnDevice {
    fn check(&self) -> Reply<'_, ()> {
        self.wall.check()
    }

    fn made(&self) -> Vec<ThreadId> {
        let all = fs::read_dir(self.home.rooms()).into_iter().flatten();
        let names = all.flatten().map(|entry| entry.file_name());
        names
            .filter_map(|name| name.to_str()?.parse().ok())
            .collect()
    }

    fn room_of(&self, thread: ThreadId) -> Result<Option<ItsRoom>, String> {
        let Some(ItsPlace { room, work }) = self.place_of(thread)? else {
            return Ok(None);
        };
        Ok(Some(ItsRoom {
            sockets: room.sockets(),
            starts: Arc::new(InRoom {
                wall: self.wall.clone(),
                behind: self.behind(&room, work),
                program: self.program.clone(),
            }),
        }))
    }
}
