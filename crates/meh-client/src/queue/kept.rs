use super::Waiting;
use meh_link::keys::replace_private;
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::Duration,
};

const FLUSHES_WITHIN: Duration = Duration::from_secs(1);

pub struct Kept(Option<Sender<Job>>);

enum Job {
    Keep(Vec<u8>),
    Flush(Sender<()>),
}

fn read(file: &Path) -> Vec<Waiting> {
    let kept = fs::read(file).ok();
    let kept = kept.and_then(|bytes| serde_json::from_slice::<Vec<Value>>(&bytes).ok());
    let each = kept.into_iter().flatten();
    each.filter_map(|waiting| {
        serde_json::from_value(waiting)
            .inspect_err(|error| {
                tracing::warn!("exception.message" = %error, "couldn't read a change that waited");
            })
            .ok()
    })
    .collect()
}

fn write(file: &Path, jobs: &Receiver<Job>) {
    while let Ok(first) = jobs.recv() {
        let (mut newest, mut flushed) = (None, vec![]);
        for job in std::iter::once(first).chain(jobs.try_iter()) {
            match job {
                Job::Keep(bytes) => newest = Some(bytes),
                Job::Flush(done) => flushed.push(done),
            }
        }
        let kept = match newest {
            Some(bytes) if bytes == b"[]" => match fs::remove_file(file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            },
            Some(bytes) => replace_private(file, &bytes),
            None => Ok(()),
        };
        if let Err(error) = kept {
            tracing::warn!("exception.message" = %error, "couldn't keep what waits for the gateway");
        }
        for done in flushed {
            let _ = done.send(());
        }
    }
}

impl Kept {
    pub fn memory() -> Self {
        Self(None)
    }

    pub fn open(file: PathBuf) -> (Vec<Waiting>, Self) {
        let all = read(&file);
        let (jobs, asked) = channel();
        let writer = thread::Builder::new().name("queue".into());
        let writer = writer.spawn(move || write(&file, &asked));
        if let Err(error) = &writer {
            tracing::warn!("exception.message" = %error, "couldn't keep what waits for the gateway");
        }
        (all, Self(writer.is_ok().then_some(jobs)))
    }

    pub fn keep(&self, all: &[&Waiting]) {
        if let (Some(jobs), Ok(bytes)) = (&self.0, serde_json::to_vec(all)) {
            let _ = jobs.send(Job::Keep(bytes));
        }
    }

    pub fn flush(&self) {
        if let Some(jobs) = &self.0 {
            let (done, flushed) = channel();
            let _ = jobs.send(Job::Flush(done));
            let _ = flushed.recv_timeout(FLUSHES_WITHIN);
        }
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        self.flush();
    }
}
