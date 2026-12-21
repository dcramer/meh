use super::{
    room::Room,
    starting::InRoom,
    wall::{Behind, Wall, toolchains},
};
use crate::{
    home::Home,
    processes::Environment,
    runner::everywhere::{ItsRoom, Rooms},
    search_path,
};
use meh_proto::id::ThreadId;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

const PLAIN_PATH: &str = "/usr/local/bin:/usr/bin:/bin";
const LANGUAGE: &str = "C.UTF-8";

pub trait LivesIn: Send + Sync {
    fn sandbox_of(&self, thread: ThreadId) -> Result<Option<PathBuf>, String>;
}

pub struct OnDevice {
    pub home: Home,
    pub person: PathBuf,
    pub program: PathBuf,
    pub wall: Arc<dyn Wall>,
    pub lives_in: Arc<dyn LivesIn>,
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
    fn made(&self) -> Vec<ThreadId> {
        let all = fs::read_dir(self.home.rooms()).into_iter().flatten();
        let names = all.flatten().map(|entry| entry.file_name());
        names
            .filter_map(|name| name.to_str()?.parse().ok())
            .collect()
    }

    fn room_of(&self, thread: ThreadId) -> Result<Option<ItsRoom>, String> {
        let Some(work) = self.lives_in.sandbox_of(thread)? else {
            return Ok(None);
        };
        let room = Room::of(&self.home.rooms(), thread);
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
