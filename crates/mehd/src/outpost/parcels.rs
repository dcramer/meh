use super::{
    NO_GATEWAY, Outpost,
    elsewhere::{BACK_WITHIN, LOOKS_EVERY},
};
use crate::{
    disk_reserve::{check_room, describe_write_error},
    files::{CanSee, Names, link},
    formatting::error_string,
    gateway_client::DownloadError,
    habitat::{ExportError, ExportLimits, ExportedFile, read_up_to},
    incoming_file::IncomingFile,
};
use axum::body::Body;
use futures_core::Stream as _;
use meh_link::{
    answer::Failure,
    api::{
        ForThread, ThreadCommand,
        files::GetEnclosed,
        parcels::{Enclosed, Parcel},
    },
    build::sum_of,
    problem::Problem,
    size::{MB, words},
};
use meh_proto::{
    content::Block,
    id::{ParcelId, ThreadId},
};
use std::{
    collections::HashMap,
    fs::File,
    future::poll_fn,
    io,
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
};
use tokio::time::Instant;

#[derive(Default)]
pub(super) struct Offered(HashMap<ParcelId, Offer>);

#[derive(Clone)]
struct Offer {
    from: ThreadId,
    files: Vec<Arc<OnOffer>>,
}

struct OnOffer {
    path: PathBuf,
    about: Enclosed,
    file: Arc<File>,
}

pub struct Sending {
    outpost: Outpost,
    pub parcel: Parcel,
}

impl Drop for Sending {
    fn drop(&mut self) {
        self.outpost.offered().0.remove(&self.parcel.id);
    }
}

pub struct Found {
    pub name: String,
    pub path: PathBuf,
}

pub struct Contents {
    pub name: String,
    pub bytes: Vec<u8>,
}

fn why_not(given: &str, why: ExportError) -> Problem {
    let problem = Problem::usage(why.describe(given));
    match why {
        ExportError::IsAFolder => problem.hint("an archive of it"),
        ExportError::IsASecret => Problem::refused(problem.text),
        _ => problem,
    }
}

fn name_of(given: &str) -> String {
    let name = Path::new(given).file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

pub fn links(files: &[Found]) -> Result<Vec<Block>, String> {
    let links = files.iter().map(|file| link(&file.path));
    links.collect::<io::Result<_>>().map_err(error_string)
}

fn enclose(files: Vec<Found>) -> Result<(Vec<Enclosed>, Vec<Arc<OnOffer>>), String> {
    let mut all = (vec![], vec![]);
    for Found { name, path } in files {
        let couldnt = |error: io::Error| format!("couldn't read {name}: {error}");
        let file = File::open(&path).map_err(couldnt)?;
        let size = file.metadata().map_err(couldnt)?.len();
        let sum = sum_of(&path).map_err(couldnt)?;
        let about = Enclosed { name, size, sum };
        all.0.push(about.clone());
        let file = Arc::new(file);
        all.1.push(Arc::new(OnOffer { path, about, file }));
    }
    Ok(all)
}

fn fits(files: &[Found], most: u64) -> Result<(), String> {
    let mut size = 0_u64;
    for Found { name, path } in files {
        let its = path.metadata();
        let its = its.map_err(|error| format!("couldn't read {name}: {error}"))?;
        size = size.saturating_add(its.len());
    }
    match size <= most {
        true => Ok(()),
        false => Err(format!(
            "that's {}, and at most {} goes to another device",
            words(size.next_multiple_of(MB)),
            words(most)
        )),
    }
}

async fn takes(incoming: &mut IncomingFile, body: Body) -> Result<Option<String>, String> {
    let mut body = body.into_data_stream();
    while let Some(more) = poll_fn(|cx| Pin::new(&mut body).poll_next(cx)).await {
        let Ok(more) = more else { break };
        incoming.write_chunk(incoming.offset(), &more)?;
    }
    Ok((!incoming.is_complete()).then(|| "it stopped partway".to_owned()))
}

impl Outpost {
    fn offered(&self) -> std::sync::MutexGuard<'_, Offered> {
        self.0.offered.lock().unwrap()
    }

    pub async fn take_out(
        &self,
        thread: ThreadId,
        given: &str,
        limits: ExportLimits,
    ) -> Result<Result<ExportedFile, ExportError>, String> {
        let habitat = self.worker().habitat(thread).map_err(error_string)?;
        if self.holds_a_secret_at(&habitat.runs_in().join(given)) {
            return Ok(Err(ExportError::IsASecret));
        }
        habitat
            .take_out(given.to_owned(), limits)
            .await
            .map_err(error_string)
    }

    async fn take_a_file(
        &self,
        thread: ThreadId,
        given: &str,
        most: u64,
    ) -> Result<ExportedFile, Problem> {
        let exported = self
            .take_out(thread, given, ExportLimits::file(most))
            .await?;
        exported.map_err(|why| why_not(given, why))
    }

    pub async fn find_files(
        &self,
        thread: ThreadId,
        paths: &[String],
    ) -> Result<Vec<Found>, Problem> {
        let mut all = vec![];
        let mut left = self.worker().advanced().parcel_bytes;
        for given in paths {
            let name = name_of(given);
            let exported = self.take_a_file(thread, given, left).await?;
            let mut path = exported.path().to_owned();
            if exported.is_copy() {
                let (files, name) = (self.home().files(), name.clone());
                let keep = move || {
                    let size = exported.path().metadata()?.len();
                    Ok((files.keep(thread, &name, exported.path())?, size))
                };
                let kept: io::Result<_> =
                    meh_telemetry::blocking(keep).await.map_err(error_string)?;
                let (kept, size) = kept.map_err(|error| describe_write_error(&error))?;
                left = left.saturating_sub(size);
                path = kept;
            }
            all.push(Found { name, path });
        }
        Ok(all)
    }

    pub async fn read_file(
        &self,
        thread: ThreadId,
        given: &str,
        most: u64,
    ) -> Result<Contents, Problem> {
        let exported = self.take_a_file(thread, given, most).await?;
        let read = meh_telemetry::blocking(move || read_up_to(most, exported.path()));
        let (name, bytes) = (name_of(given), read.await.map_err(error_string)?);
        let bytes = bytes.map_err(|why| why_not(given, why))?;
        Ok(Contents { name, bytes })
    }

    pub async fn offer(&self, from: ThreadId, files: Vec<Found>) -> Result<Sending, String> {
        let most = self.worker().advanced().parcel_bytes;
        let enclosed = meh_telemetry::blocking(move || {
            fits(&files, most)?;
            enclose(files)
        });
        let (enclosed, files) = enclosed.await.map_err(error_string)??;
        let parcel = Parcel {
            id: ParcelId::made_at(crate::now_ms()),
            from,
            files: enclosed,
        };
        let offer = Offer { from, files };
        self.offered().0.insert(parcel.id, offer);
        let outpost = self.clone();
        Ok(Sending { outpost, parcel })
    }

    pub fn can_see(&self, thread: ThreadId) -> Result<CanSee, String> {
        let is_sandboxed = self.worker().is_sandboxed(thread).map_err(error_string)?;
        Ok(CanSee::of_one(is_sandboxed))
    }

    pub fn share_files(
        &self,
        (thread, can_see): (ThreadId, CanSee),
        with: &str,
        files: &[Found],
    ) -> Result<Vec<Block>, String> {
        let paths = files.iter().map(|file| file.path.as_path());
        self.share((thread, can_see), with, paths)
    }

    fn share<'a>(
        &self,
        (thread, can_see): (ThreadId, CanSee),
        with: &str,
        paths: impl Iterator<Item = &'a Path>,
    ) -> Result<Vec<Block>, String> {
        let files = self.home().files();
        let links = paths.map(|path| link(&files.share(thread, with, path, can_see)?));
        links.collect::<io::Result<_>>().map_err(error_string)
    }

    fn on_offer(&self, from: ThreadId, parcel: ParcelId) -> Option<Offer> {
        let offered = self.offered().0.get(&parcel).cloned();
        offered.filter(|offer| offer.from == from)
    }

    pub(super) fn enclosed(
        &self,
        from: ThreadId,
        parcel: ParcelId,
        file: usize,
    ) -> Option<(Enclosed, Arc<File>)> {
        let offer = self.on_offer(from, parcel)?;
        let its = offer.files.get(file)?;
        Some((its.about.clone(), its.file.clone()))
    }

    pub(super) async fn receive(
        &self,
        (thread, can_see): (ThreadId, CanSee),
        parcel: &Parcel,
    ) -> Result<Vec<Block>, String> {
        if let Some(own) = self.on_offer(parcel.from, parcel.id) {
            let paths = own.files.iter().map(|file| file.path.as_path());
            return self.share((thread, can_see), &parcel.id.to_string(), paths);
        }
        let its_turn = self.0.receiving.lock().unwrap().get((thread, parcel.id));
        let _alone = its_turn.lock().await;
        let (files, mut names) = (self.home().files(), Names::default());
        let there = files.of_parcel(thread, parcel.id);
        let picked = parcel.files.iter().map(|file| names.pick(&file.name));
        let picked: Vec<_> = picked.collect();
        if !there.is_dir() {
            let not_written = |error: io::Error| describe_write_error(&error);
            let coming = files.coming().map_err(not_written)?;
            check_room(coming.path(), parcel.size()).map_err(not_written)?;
            for (index, (file, name)) in parcel.files.iter().zip(&picked).enumerate() {
                let to = coming.path().join(name);
                let fetched = self.fetch(parcel, index, file, &to);
                let couldnt = |why| format!("couldn't get {}: {why}", file.name);
                fetched.await.map_err(couldnt)?;
            }
            coming.becomes(&there).map_err(not_written)?;
        }
        let links = picked.iter().map(|name| link(&there.join(name)));
        links.collect::<io::Result<_>>().map_err(error_string)
    }

    async fn fetch(
        &self,
        parcel: &Parcel,
        index: usize,
        file: &Enclosed,
        to: &Path,
    ) -> Result<(), String> {
        let incoming = IncomingFile::start(to, file.size, &file.sum);
        let mut incoming = incoming.map_err(|error| describe_write_error(&error))?;
        let gateway_client = self.gateway_client().ok_or(NO_GATEWAY)?;
        let mut gives_up = Instant::now() + BACK_WITHIN;
        while !incoming.is_complete() {
            let had = incoming.offset();
            let asked = GetEnclosed {
                thread: parcel.from,
                parcel: parcel.id,
                file: index,
                from: had,
                mark: file.sum.clone(),
            };
            let broke_off = match gateway_client.download_attachment(asked).await {
                Ok(body) => takes(&mut incoming, body).await?,
                Err(DownloadError {
                    message,
                    retryable: false,
                }) => return Err(message),
                Err(DownloadError { message, .. }) => Some(message),
            };
            let Some(why) = broke_off else { continue };
            if incoming.offset() > had {
                gives_up = Instant::now() + BACK_WITHIN;
            } else if Instant::now() >= gives_up {
                return Err(why);
            }
            tokio::time::sleep(LOOKS_EVERY).await;
        }
        let finished = meh_telemetry::blocking(move || incoming.finish());
        finished.await.map_err(error_string)?
    }

    pub(super) async fn with_its_files(
        &self,
        thread: ThreadId,
        command: &mut ForThread,
        parcel: &Parcel,
    ) -> Result<(), Failure> {
        let ForThread::ThreadCommand(ThreadCommand::Send { id, content, .. }) = command else {
            return Err("only a message brings files".into());
        };
        self.worker().summary(thread)?;
        if !self.worker().knows(thread, *id)? {
            let links = self
                .receive((thread, self.can_see(thread)?), parcel)
                .await?;
            content.splice(0..0, links);
        }
        Ok(())
    }
}
