use crate::prefs::Folder;
use std::{io, path::Path, time::Duration};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    sync::{mpsc, oneshot},
    time::{Instant, sleep, timeout},
};

#[cfg_attr(windows, path = "claim/windows.rs")]
#[cfg_attr(not(windows), path = "claim/unix.rs")]
mod door;

use door::Door;

const ANSWERS_WITHIN: Duration = Duration::from_secs(3);
const GIVES_UP_AFTER: Duration = Duration::from_secs(10);
const LOOK: Duration = Duration::from_millis(100);
const SEEN: u8 = 1;

pub enum Claim {
    First(Openings),
    AlreadyOpen,
}

pub struct Openings(mpsc::UnboundedReceiver<Opening>);

pub struct Opening(oneshot::Sender<()>);

impl Openings {
    pub async fn next(&mut self) -> Option<Opening> {
        self.0.recv().await
    }
}

impl Opening {
    pub fn answer(self) {
        let _ = self.0.send(());
    }
}

pub fn claim(folder: &Folder) -> io::Result<Claim> {
    std::fs::create_dir_all(&folder.0)?;
    let folder = folder.0.clone();
    let (tell, told) = std::sync::mpsc::channel();
    let serving = move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        let runtime = match runtime {
            Ok(runtime) => runtime,
            Err(error) => return drop(tell.send(Err(error))),
        };
        runtime.block_on(async {
            let door = match take_or_knock(&folder).await {
                Ok(Some(door)) => door,
                Ok(None) => return drop(tell.send(Ok(Claim::AlreadyOpen))),
                Err(error) => return drop(tell.send(Err(error))),
            };
            let (asks, openings) = mpsc::unbounded_channel();
            let _ = tell.send(Ok(Claim::First(Openings(openings))));
            tokio::select! {
                () = answer(door, &asks) => {}
                () = asks.closed() => {}
            }
        });
    };
    std::thread::Builder::new()
        .name("meh-openings".into())
        .spawn(serving)?;
    told.recv()
        .unwrap_or_else(|_| Err(io::ErrorKind::BrokenPipe.into()))
}

async fn take_or_knock(folder: &Path) -> io::Result<Option<Door>> {
    let gives_up = Instant::now() + GIVES_UP_AFTER;
    loop {
        if let Some(door) = Door::take(folder)? {
            return Ok(Some(door));
        }
        if matches!(timeout(ANSWERS_WITHIN, knock(folder)).await, Ok(Ok(SEEN))) {
            return Ok(None);
        }
        if Instant::now() > gives_up {
            let why = "meh is open already, but doesn't answer";
            return Err(io::Error::new(io::ErrorKind::TimedOut, why));
        }
        sleep(LOOK).await;
    }
}

async fn knock(folder: &Path) -> io::Result<u8> {
    door::knock(folder).await?.read_u8().await
}

async fn answer(mut door: Door, asks: &mpsc::UnboundedSender<Opening>) {
    loop {
        let Ok(mut caller) = door.next().await else {
            sleep(LOOK).await;
            continue;
        };
        let (seen, was_seen) = oneshot::channel();
        if asks.send(Opening(seen)).is_err() {
            return;
        }
        if was_seen.await.is_ok() && caller.write_u8(SEEN).await.is_ok() {
            let until_it_leaves = caller.read_u8();
            let _ = timeout(ANSWERS_WITHIN, until_it_leaves).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::DeviceId;

    fn folder(name: &str) -> Folder {
        let name = format!("meh-{name}-{}", DeviceId::made_at(meh_client::now_ms()));
        Folder(std::env::temp_dir().join(name))
    }

    fn first(folder: &Folder) -> Openings {
        match claim(folder).unwrap() {
            Claim::First(openings) => openings,
            Claim::AlreadyOpen => panic!("nothing else is open"),
        }
    }

    #[tokio::test]
    async fn opening_it_again_brings_back_the_one_thats_open() {
        let folder = folder("again");
        let mut openings = first(&folder);
        for _ in 0..2 {
            let again = folder.clone();
            let second = meh_telemetry::blocking(move || claim(&again));
            openings.next().await.unwrap().answer();
            assert!(matches!(second.await.unwrap().unwrap(), Claim::AlreadyOpen));
        }
        std::fs::remove_dir_all(folder.0).unwrap();
    }

    #[tokio::test]
    async fn one_that_quits_instead_of_answering_is_replaced() {
        let folder = folder("quits");
        let mut openings = first(&folder);
        let next = folder.clone();
        let second = meh_telemetry::blocking(move || claim(&next));
        drop(openings.next().await.unwrap());
        drop(openings);
        assert!(matches!(second.await.unwrap().unwrap(), Claim::First(_)));
        std::fs::remove_dir_all(folder.0).unwrap();
    }

    #[test]
    fn each_folder_has_its_own() {
        let [one, other] = ["one", "other"].map(folder);
        let _both = [first(&one), first(&other)];
        for folder in [one, other] {
            std::fs::remove_dir_all(folder.0).unwrap();
        }
    }
}
