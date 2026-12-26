use super::{block, names};
use crate::{habitat::sandbox::layout::SandboxLayout, ports};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    net::{Ipv4Addr, TcpListener},
    ops::Range,
    path::PathBuf,
};

const DOORS: Range<u16> = 10_000..20_000;
const TRIES: usize = 1000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub name: String,
    pub door: u16,
}

fn file(layout: &SandboxLayout) -> PathBuf {
    layout.isolation_dir().join("kept.json")
}

fn open(port: u16) -> io::Result<TcpListener> {
    ports::kept_to_itself(TcpListener::bind((Ipv4Addr::LOCALHOST, port))?)
}

fn open_a_new_one() -> io::Result<(u16, TcpListener)> {
    let any = std::iter::repeat_with(|| rand::random_range(DOORS)).take(TRIES);
    any.filter(|port| block::is_free(*port))
        .find_map(|port| Some((port, open(port).ok()?)))
        .ok_or_else(|| io::ErrorKind::AddrInUse.into())
}

impl Kept {
    pub fn of(layout: &SandboxLayout) -> io::Result<Option<Self>> {
        match fs::read(file(layout)) {
            Ok(kept) => Ok(Some(serde_json::from_slice(&kept)?)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn keep(self, layout: &SandboxLayout) -> io::Result<Self> {
        let (file, new) = (file(layout), file(layout).with_extension("new"));
        fs::create_dir_all(layout.isolation_dir())?;
        fs::write(&new, serde_json::to_vec(&self)?)?;
        fs::rename(new, file)?;
        Ok(self)
    }

    pub fn open(layout: &SandboxLayout) -> io::Result<(Self, TcpListener)> {
        let kept = Self::of(layout)?;
        if let Some(kept) = &kept {
            match open(kept.door) {
                Ok(listener) => return Ok((kept.clone(), listener)),
                Err(error) if error.kind() != io::ErrorKind::AddrInUse => return Err(error),
                Err(error) => {
                    let still_runs = names::who_knows(&kept.name).map_err(io::Error::other)?;
                    if !still_runs.is_empty() {
                        return Err(error);
                    }
                }
            }
        }
        let new_name = || format!("{}.{:032x}", names::OF_EVERY_ROOM, rand::random::<u128>());
        let name = kept.map_or_else(new_name, |kept| kept.name);
        let (door, listener) = open_a_new_one()?;
        Ok((Self { name, door }.keep(layout)?, listener))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::ThreadId;

    #[test]
    fn a_room_keeps_its_name_and_its_port_unless_nothing_runs_and_the_port_is_taken() {
        let folder = meh_testing::Folder::new();
        let layout = SandboxLayout::for_thread(&folder, ThreadId::made_at(1));
        let (kept, listener) = Kept::open(&layout).unwrap();
        drop(listener);
        let (again, listener) = Kept::open(&layout).unwrap();
        assert_eq!(again, kept);
        let (moved, _new) = Kept::open(&layout).unwrap();
        assert_eq!(moved.name, kept.name);
        assert_ne!(moved.door, kept.door);
        drop(listener);
        assert_eq!(Kept::of(&layout).unwrap(), Some(moved));
    }
}
