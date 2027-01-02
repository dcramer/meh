use super::{
    LocalDevice, NO_GATEWAY,
    remote_lookup::{RETRY_POLL_INTERVAL, RETRY_TIMEOUT},
};
use crate::{
    gateway_client::DownloadError,
    habitat::{ExportError, ExportLimits, ExportedFile, read_up_to},
};
use axum::body::Body;
use futures_core::Stream as _;
use meh_daemon_common::{
    disk_reserve::{check_room, describe_write_error},
    files::{CanSee, Names, link},
    formatting::error_string,
    incoming_file::IncomingFile,
};
use meh_link::{
    api::{
        ThreadCommand, ThreadRequest,
        file_transfer::{BundledFile, FileBundle},
        files::GetEnclosed,
    },
    build::sum_of,
    byte_size::{MB, format_bytes},
    cli_error::CliError,
    rpc::RpcError,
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
pub(super) struct OfferedTransfers(HashMap<ParcelId, TransferOffer>);

#[derive(Clone)]
struct TransferOffer {
    from: ThreadId,
    files: Vec<Arc<OfferedFile>>,
}

struct OfferedFile {
    path: PathBuf,
    about: BundledFile,
    file: Arc<File>,
}

pub struct ActiveTransfer {
    local_device: LocalDevice,
    pub parcel: FileBundle,
}

impl Drop for ActiveTransfer {
    fn drop(&mut self) {
        self.local_device
            .offered_transfers()
            .0
            .remove(&self.parcel.id);
    }
}

pub struct TransferFile {
    pub name: String,
    pub path: PathBuf,
}

pub struct FileContents {
    pub name: String,
    pub bytes: Vec<u8>,
}

fn export_error_to_problem(given: &str, why: ExportError) -> CliError {
    let problem = CliError::usage(why.describe(given));
    match why {
        ExportError::IsDirectory => problem.hint("an archive of it"),
        ExportError::SecretPath => CliError::refused(problem.text),
        _ => problem,
    }
}

fn file_name_from_path(given: &str) -> String {
    let name = Path::new(given).file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

pub fn file_link_blocks(files: &[TransferFile]) -> Result<Vec<Block>, String> {
    let links = files.iter().map(|file| link(&file.path));
    links.collect::<io::Result<_>>().map_err(error_string)
}

fn prepare_transfer_files(
    files: Vec<TransferFile>,
) -> Result<(Vec<BundledFile>, Vec<Arc<OfferedFile>>), String> {
    let mut all = (vec![], vec![]);
    for TransferFile { name, path } in files {
        let couldnt = |error: io::Error| format!("couldn't read {name}: {error}");
        let file = File::open(&path).map_err(couldnt)?;
        let size = file.metadata().map_err(couldnt)?.len();
        let sum = sum_of(&path).map_err(couldnt)?;
        let about = BundledFile { name, size, sum };
        all.0.push(about.clone());
        let file = Arc::new(file);
        all.1.push(Arc::new(OfferedFile { path, about, file }));
    }
    Ok(all)
}

fn check_transfer_size_limit(files: &[TransferFile], most: u64) -> Result<(), String> {
    let mut size = 0_u64;
    for TransferFile { name, path } in files {
        let its = path.metadata();
        let its = its.map_err(|error| format!("couldn't read {name}: {error}"))?;
        size = size.saturating_add(its.len());
    }
    match size <= most {
        true => Ok(()),
        false => Err(format!(
            "that's {}, and at most {} goes to another device",
            format_bytes(size.next_multiple_of(MB)),
            format_bytes(most)
        )),
    }
}

async fn write_response_body(
    incoming: &mut IncomingFile,
    body: Body,
) -> Result<Option<String>, String> {
    let mut body = body.into_data_stream();
    while let Some(more) = poll_fn(|cx| Pin::new(&mut body).poll_next(cx)).await {
        let Ok(more) = more else { break };
        incoming.write_chunk(incoming.offset(), &more)?;
    }
    Ok((!incoming.is_complete()).then(|| "it stopped partway".to_owned()))
}

impl LocalDevice {
    fn offered_transfers(&self) -> std::sync::MutexGuard<'_, OfferedTransfers> {
        self.0.offered_transfers.lock().unwrap()
    }

    pub async fn export_file(
        &self,
        thread: ThreadId,
        given: &str,
        mut limits: ExportLimits,
    ) -> Result<Result<ExportedFile, ExportError>, String> {
        let habitat = self.worker().habitat(thread).map_err(error_string)?;
        limits.home = Some(self.0.user.clone());
        limits.files_root = Some(self.home().files().root().to_owned());
        limits.sandbox_sign_ins = Some(self.home().sign_ins_of_sandboxes());
        if !limits.allow_directory && self.worker().is_sandboxed(thread).map_err(error_string)? {
            self.until_ready().await.map_err(error_string)?;
            limits.artifact_folders = self.thread_artifact_folders(thread);
        }
        habitat
            .export_file(given.to_owned(), limits)
            .await
            .map_err(error_string)
    }

    async fn export_single_file(
        &self,
        thread: ThreadId,
        given: &str,
        most: u64,
    ) -> Result<ExportedFile, CliError> {
        let exported = self
            .export_file(thread, given, ExportLimits::file(most))
            .await?;
        exported.map_err(|why| export_error_to_problem(given, why))
    }

    pub async fn collect_transfer_files(
        &self,
        thread: ThreadId,
        paths: &[String],
    ) -> Result<Vec<TransferFile>, CliError> {
        let mut all = vec![];
        let mut left = self.worker().advanced().parcel_bytes;
        for given in paths {
            let name = file_name_from_path(given);
            let exported = self.export_single_file(thread, given, left).await?;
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
            all.push(TransferFile { name, path });
        }
        Ok(all)
    }

    pub async fn read_file(
        &self,
        thread: ThreadId,
        given: &str,
        most: u64,
    ) -> Result<FileContents, CliError> {
        let exported = self.export_single_file(thread, given, most).await?;
        let read = meh_telemetry::blocking(move || read_up_to(most, exported.path()));
        let (name, bytes) = (
            file_name_from_path(given),
            read.await.map_err(error_string)?,
        );
        let bytes = bytes.map_err(|why| export_error_to_problem(given, why))?;
        Ok(FileContents { name, bytes })
    }

    pub async fn offer_transfer(
        &self,
        from: ThreadId,
        files: Vec<TransferFile>,
    ) -> Result<ActiveTransfer, String> {
        let most = self.worker().advanced().parcel_bytes;
        let enclosed = meh_telemetry::blocking(move || {
            check_transfer_size_limit(&files, most)?;
            prepare_transfer_files(files)
        });
        let (enclosed, files) = enclosed.await.map_err(error_string)??;
        let parcel = FileBundle {
            id: ParcelId::made_at(crate::now_ms()),
            from,
            files: enclosed,
        };
        let offer = TransferOffer { from, files };
        self.offered_transfers().0.insert(parcel.id, offer);
        let local_device = self.clone();
        Ok(ActiveTransfer {
            local_device,
            parcel,
        })
    }

    pub fn file_visibility(&self, thread: ThreadId) -> Result<CanSee, String> {
        let is_sandboxed = self.worker().is_sandboxed(thread).map_err(error_string)?;
        Ok(CanSee::of_one(is_sandboxed))
    }

    pub fn share_files(
        &self,
        (thread, can_see): (ThreadId, CanSee),
        with: &str,
        files: &[TransferFile],
    ) -> Result<Vec<Block>, String> {
        let paths = files.iter().map(|file| file.path.as_path());
        self.share_paths((thread, can_see), with, paths)
    }

    fn share_paths<'a>(
        &self,
        (thread, can_see): (ThreadId, CanSee),
        with: &str,
        paths: impl Iterator<Item = &'a Path>,
    ) -> Result<Vec<Block>, String> {
        let files = self.home().files();
        let links = paths.map(|path| link(&files.share(thread, with, path, can_see)?));
        links.collect::<io::Result<_>>().map_err(error_string)
    }

    fn find_transfer_offer(&self, from: ThreadId, parcel: ParcelId) -> Option<TransferOffer> {
        let offered = self.offered_transfers().0.get(&parcel).cloned();
        offered.filter(|offer| offer.from == from)
    }

    pub(super) fn offered_file(
        &self,
        from: ThreadId,
        parcel: ParcelId,
        file: usize,
    ) -> Option<(BundledFile, Arc<File>)> {
        let offer = self.find_transfer_offer(from, parcel)?;
        let its = offer.files.get(file)?;
        Some((its.about.clone(), its.file.clone()))
    }

    pub(super) async fn receive_transfer(
        &self,
        (thread, can_see): (ThreadId, CanSee),
        parcel: &FileBundle,
    ) -> Result<Vec<Block>, String> {
        if let Some(own) = self.find_transfer_offer(parcel.from, parcel.id) {
            let paths = own.files.iter().map(|file| file.path.as_path());
            return self.share_paths((thread, can_see), &parcel.id.to_string(), paths);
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
                let fetched = self.download_transfer_file(parcel, index, file, &to);
                let couldnt = |why| format!("couldn't get {}: {why}", file.name);
                fetched.await.map_err(couldnt)?;
            }
            coming.becomes(&there).map_err(not_written)?;
        }
        let links = picked.iter().map(|name| link(&there.join(name)));
        links.collect::<io::Result<_>>().map_err(error_string)
    }

    async fn download_transfer_file(
        &self,
        parcel: &FileBundle,
        index: usize,
        file: &BundledFile,
        to: &Path,
    ) -> Result<(), String> {
        let incoming = IncomingFile::start(to, file.size, &file.sum);
        let mut incoming = incoming.map_err(|error| describe_write_error(&error))?;
        let gateway_client = self.gateway_client().ok_or(NO_GATEWAY)?;
        let mut gives_up = Instant::now() + RETRY_TIMEOUT;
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
                Ok(body) => write_response_body(&mut incoming, body).await?,
                Err(DownloadError {
                    message,
                    retryable: false,
                }) => return Err(message),
                Err(DownloadError { message, .. }) => Some(message),
            };
            let Some(why) = broke_off else { continue };
            if incoming.offset() > had {
                gives_up = Instant::now() + RETRY_TIMEOUT;
            } else if Instant::now() >= gives_up {
                return Err(why);
            }
            tokio::time::sleep(RETRY_POLL_INTERVAL).await;
        }
        let finished = meh_telemetry::blocking(move || incoming.finish());
        finished.await.map_err(error_string)?
    }

    pub(super) async fn attach_transfer_to_message(
        &self,
        thread: ThreadId,
        command: &mut ThreadRequest,
        parcel: &FileBundle,
    ) -> Result<(), RpcError> {
        let ThreadRequest::ThreadCommand(ThreadCommand::Send { id, content, .. }) = command else {
            return Err("only a message brings files".into());
        };
        self.worker().summary(thread)?;
        if !self.worker().knows(thread, *id)? {
            let links = self
                .receive_transfer((thread, self.file_visibility(thread)?), parcel)
                .await?;
            content.splice(0..0, links);
        }
        Ok(())
    }
}
