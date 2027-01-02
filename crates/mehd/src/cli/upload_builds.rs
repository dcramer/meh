use super::{
    devices,
    gateway_client::{self, Reach},
    out::Out,
    updates,
};
use crate::cli_error::{CliError, Result};
use meh_daemon_common::update::rollback;
use meh_link::{
    api::{
        ErrorCode, Index, WorkerInfo,
        updates::{Failing, GiveBuildPart, OfferBuilds, Updating, UploadBuild},
    },
    build::{Build, MOST_REPEATS, PART, STREAM_CHUNK, StreamPacker, pack, sum_of},
    client::ClientError,
    pairing::Bytes,
    release::{Channel, name as version_name},
    release_manifest::{ReleaseManifest, SignedManifest},
};
use meh_proto::id::DeviceId;
use serde_json::json;
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    io::{self, Read as _, SeekFrom},
    path::Path,
    time::{Duration, Instant},
};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncSeekExt},
    sync::mpsc,
};

const LONG_ENOUGH: Duration = Duration::from_secs(15 * 60);
const LINKS_WITHIN: Duration = Duration::from_secs(60);
const READY_WITHIN: Duration = rollback::REACHES_WITHIN.saturating_add(Duration::from_secs(60));
const BETWEEN: Duration = Duration::from_secs(1);
const LIST: &str = "release.txt";

async fn part(file: &mut File, at: u64, size: u64) -> Result<Bytes> {
    file.seek(SeekFrom::Start(at)).await?;
    let left = size.saturating_sub(at).min(PART as u64);
    let mut bytes = vec![0; usize::try_from(left).unwrap_or(PART)];
    file.read_exact(&mut bytes).await?;
    Ok(Bytes(pack(&bytes)?))
}

struct ChannelStream(mpsc::Receiver<std::result::Result<Vec<u8>, io::Error>>);

impl futures_core::Stream for ChannelStream {
    type Item = std::result::Result<Vec<u8>, io::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

fn streamed_body(path: &Path) -> std::result::Result<reqwest::Body, ClientError> {
    let mut file = std::fs::File::open(path).map_err(|_| ClientError::Lost)?;
    let (tx, rx) = mpsc::channel::<std::result::Result<Vec<u8>, io::Error>>(8);
    drop(meh_telemetry::blocking(move || {
        let mut packer = StreamPacker::default();
        let mut buf = vec![0u8; STREAM_CHUNK];
        loop {
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => match packer.push(&buf[..n]) {
                    Ok(packed) if !packed.is_empty() => {
                        if tx.blocking_send(Ok(packed)).is_err() {
                            return;
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        let _ = tx.blocking_send(Err(error));
                        return;
                    }
                },
                Err(error) => {
                    let _ = tx.blocking_send(Err(error));
                    return;
                }
            }
        }
        match packer.finish() {
            Ok(packed) if !packed.is_empty() => {
                let _ = tx.blocking_send(Ok(packed));
            }
            Ok(_) => {}
            Err(error) => {
                let _ = tx.blocking_send(Err(error));
            }
        }
    }));
    Ok(reqwest::Body::wrap_stream(ChannelStream(rx)))
}

async fn give_streamed(
    reach: &Reach,
    build: &Build,
    from: &Path,
) -> std::result::Result<(), ClientError> {
    let path = from.join(&build.file);
    let upload = UploadBuild {
        sum: build.sum.clone(),
    };
    let taken = reach.upload_raw(&upload, || streamed_body(&path)).await?;
    if taken.at < build.size {
        return Err(ClientError::Lost);
    }
    Ok(())
}

async fn give(reach: &Reach, build: &Build, from: &Path) -> Result<()> {
    let mut file = File::open(from.join(&build.file)).await?;
    let (mut at, mut repeats) = (0, 0);
    while at < build.size {
        let part = GiveBuildPart {
            sum: build.sum.clone(),
            at,
            bytes: part(&mut file, at, build.size).await?,
            packed: true,
        };
        let taken = reach.ask(part).await?;
        repeats += u32::from(taken.at <= at);
        if repeats > MOST_REPEATS {
            return Err("the upload to your gateway was incomplete. Try again".into());
        }
        at = taken.at;
    }
    Ok(())
}

struct Brought {
    text: String,
    set: ReleaseManifest,
    builds: Vec<Build>,
}

fn brought(from: &Path) -> Result<Brought> {
    let list = from.join(LIST);
    let cant = |why: String| CliError::from(format!("{} can't be used: {why}", from.display()));
    let text = std::fs::read_to_string(&list).map_err(|_| {
        let what = "it needs a folder with a release.txt and the mehds it lists";
        CliError::usage(what).hint("mise install-meh mehd")
    })?;
    let set = ReleaseManifest::read(&text).map_err(|why| cant(why.to_string()))?;
    let own = SignedManifest::own(text.clone());
    let missing = set.mehds().find(|file| !from.join(file).is_file());
    if let Some(file) = missing {
        return Err(cant(format!(
            "{file} is listed in the manifest, but missing"
        )));
    }
    let builds: Vec<_> = set
        .mehds()
        .filter_map(|file| own.build(&set, file, Channel::Dev))
        .collect();
    if builds.is_empty() {
        return Err(cant("its list has no mehd".to_owned()));
    }
    for build in &builds {
        if sum_of(&from.join(&build.file))? != build.sum {
            return Err(cant(format!(
                "{} doesn't match the checksum in the manifest",
                build.file
            )));
        }
    }
    Ok(Brought { text, set, builds })
}

fn kind(info: &WorkerInfo) -> &str {
    let running = info.update.build.as_ref();
    running.map_or("", |running| running.file.as_str())
}

fn only_releases(name: &str, info: &WorkerInfo) -> String {
    let its = version_name(&info.update.release);
    format!("{name} runs {its}, which only accepts releases. Update it there once")
}

struct Following<'a> {
    set: &'a ReleaseManifest,
    gateway: DeviceId,
    failed_before: BTreeMap<DeviceId, Option<u64>>,
    done: BTreeSet<DeviceId>,
}

fn failed_ms(info: &WorkerInfo) -> Option<u64> {
    info.update.next.as_ref().and_then(|new| new.failed_ms)
}

impl Following<'_> {
    fn why_it_failed(&self, index: &Index, id: DeviceId) -> Option<String> {
        let info = index.workers.get(&id)?;
        let new = info.update.next.as_ref();
        let its = self.set.sum_of(kind(info));
        let is_it = new.is_some_and(|new| Some(new.sum.as_str()) == its && new.went_wrong());
        let before = self.failed_before.get(&id).copied().flatten();
        if is_it && failed_ms(info) != before {
            return Updating::by_itself(new?, false).failure();
        }
        let state = index.update_of(id)?.is;
        match &state {
            Updating::Failed {
                how: Failing::NotSent,
                ..
            } => state.failure(),
            _ => None,
        }
    }

    fn look(&mut self, index: &Index, say: &mut impl FnMut(String)) -> Result<bool> {
        let shown = version_name(&self.set.release);
        let name_of = |id: DeviceId| index.state.device_name(id);
        let Some(gateway) = index.workers.get(&self.gateway) else {
            return Ok(false);
        };
        if !gateway.update.has_settled_on(self.set) {
            return match self.why_it_failed(index, self.gateway) {
                Some(why) => Err(why.into()),
                None => Ok(false),
            };
        }
        if self.done.insert(self.gateway) {
            say(format!(
                "{}, your gateway, runs {shown}.",
                name_of(self.gateway)
            ));
        }
        for (id, info) in &index.workers {
            if self.done.contains(id) {
                continue;
            }
            let name = name_of(*id);
            let running = info.update.build.as_ref();
            let said = if !index.device(*id).is_there() {
                format!("{name} is offline and will be updated when it reconnects.")
            } else if running.is_none() {
                continue;
            } else if info.update.has_settled_on(self.set) {
                format!("{name} runs {shown}.")
            } else if let Some(why) = updates::why_not(index, *id) {
                format!("{name} wasn't updated. {why}.")
            } else if let Some(why) = self.why_it_failed(index, *id) {
                format!("{name} wasn't updated. {why}")
            } else {
                continue;
            };
            self.done.insert(*id);
            say(said);
        }
        Ok(index.workers.keys().all(|id| self.done.contains(id)))
    }
}

async fn follow(reach: &Reach, set: &ReleaseManifest, mut say: impl FnMut(String)) -> Result<()> {
    let workers = reach.index.workers.iter();
    let mut following = Following {
        set,
        gateway: reach.gateway(),
        failed_before: workers.map(|(id, info)| (*id, failed_ms(info))).collect(),
        done: BTreeSet::new(),
    };
    loop {
        if let Ok(mut news) = reach.news().await {
            let mut index = Index::default();
            loop {
                match news.next().await {
                    Ok(news) => index.apply(news),
                    Err(ClientError::Unreadable(_)) => continue,
                    Err(_) => break,
                }
                if following.look(&index, &mut say)? {
                    return Ok(());
                }
            }
        }
        tokio::time::sleep(BETWEEN).await;
    }
}

async fn gateway_thats_there() -> Result<Reach> {
    let until = Instant::now() + LINKS_WITHIN;
    loop {
        let reach = gateway_client::connect().await?;
        let its = reach.index.device(reach.gateway());
        if its.is_online() {
            return Ok(reach);
        }
        if Instant::now() > until {
            return Err(devices::isnt_there(
                &reach.device_name(reach.gateway()),
                &its,
            ));
        }
        tokio::time::sleep(BETWEEN).await;
    }
}

struct Sending<'a> {
    reach: &'a Reach,
    from: &'a Path,
    brought: &'a Brought,
    streaming_unsupported: Cell<bool>,
}

impl Sending<'_> {
    async fn send(&self, builds: Vec<Build>, out: Out) -> Result<bool> {
        let offer = OfferBuilds {
            builds,
            set: Some(self.brought.text.clone()),
        };
        let mut has_said = false;
        let waits = |why: &str| {
            if !std::mem::replace(&mut has_said, true) {
                out.say(format!("Waiting, since {why}"));
            }
        };
        let offered = self.reach.ask_once_ready(&offer, READY_WITHIN, waits).await;
        let wants = offered?.wants;
        let uploaded = !wants.is_empty();
        for build in offer.builds.iter().filter(|it| wants.contains(&it.sum)) {
            if !self.streaming_unsupported.get() {
                match give_streamed(self.reach, build, self.from).await {
                    Ok(()) => continue,
                    Err(ClientError::Refused {
                        code: ErrorCode::UnknownRequest,
                        ..
                    }) => {
                        self.streaming_unsupported.set(true);
                    }
                    Err(error) => return Err(self.reach.error(error)),
                }
            }
            give(self.reach, build, self.from).await?;
        }
        Ok(uploaded)
    }
}

pub async fn send(from: &Path, no_wait: bool, out: Out) -> Result<()> {
    let brought = brought(from)?;
    let reach = gateway_thats_there().await?;
    let gateway = reach.gateway();
    let sending = Sending {
        reach: &reach,
        from,
        brought: &brought,
        streaming_unsupported: Cell::new(false),
    };
    if let Some(info) = reach.index.workers.get(&gateway) {
        let name = reach.device_name(gateway);
        if info.update.only_takes_releases() {
            return Err(only_releases(&name, info).into());
        }
    }
    let uploaded = sending.send(brought.builds.clone(), out).await?;
    let set = &brought.set;
    let shown = version_name(&set.release);
    if no_wait {
        let line = match uploaded {
            true => format!(
                "Uploaded {shown} to your gateway; devices are updating in the background. See: meh update --all --check"
            ),
            false => format!(
                "Your gateway already has {shown}; devices are updating in the background. See: meh update --all --check"
            ),
        };
        out.say(line);
        out.data(&json!({"version": set.release, "build": set.number}));
        return Ok(());
    }
    let following = follow(&reach, set, |line| out.say(line));
    match tokio::time::timeout(LONG_ENOUGH, following).await {
        Ok(ended) => ended?,
        Err(_) => out.say(format!(
            "Not every device has {shown} yet. See: meh update --all --check"
        )),
    }
    out.data(&json!({"version": set.release, "build": set.number}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::updates::{Blocked, UpdateState, UpdateThere},
        build::Running,
    };

    const ITS: &str = "mehd-linux-x64";

    fn set() -> ReleaseManifest {
        let sum = "a".repeat(64);
        let list = format!("mehd 2.0.0-dev.8\nbuild 8\nfor dev\nkey ours\n{sum}  {ITS}  9\n");
        ReleaseManifest::read(&list).unwrap()
    }

    fn runs(release: &str, sum: &str) -> WorkerInfo {
        WorkerInfo {
            online: true,
            update: UpdateThere {
                release: release.into(),
                build: Some(Running {
                    file: ITS.into(),
                    sum: sum.repeat(64),
                    follows_channels: true,
                    ..Running::default()
                }),
                ..UpdateThere::default()
            },
            ..WorkerInfo::default()
        }
    }

    fn looks(all: Vec<(WorkerInfo, Option<Blocked>)>) -> (bool, Vec<String>) {
        let set = set();
        let ids: Vec<_> = (1..).map(DeviceId::made_at).take(all.len()).collect();
        let gateway = ids[0];
        let (workers, blocked): (Vec<_>, Vec<_>) = all.into_iter().unzip();
        let state = |by| UpdateState {
            is: Updating::Blocked { by },
            ..UpdateState::default()
        };
        let updates = ids.iter().copied().zip(blocked);
        let updates = updates.filter_map(|(id, by)| Some((id, state(by?))));
        let mut index = Index {
            updates: Some(updates.collect()),
            workers: ids.iter().copied().zip(workers).collect(),
            ..Index::default()
        };
        index.state.channel = Some(Channel::Dev);
        let mut following = Following {
            set: &set,
            gateway,
            failed_before: BTreeMap::new(),
            done: BTreeSet::new(),
        };
        let mut said = vec![];
        let is_done = following.look(&index, &mut |line| said.push(line)).unwrap();
        (is_done, said)
    }

    #[test]
    fn it_waits_for_the_gateway_then_tells_why_a_device_stays_behind() {
        let old = || (runs("2.0.0-dev.7", "b"), None);
        let new = || (runs("2.0.0-dev.8", "a"), None);
        let nothing_yet = (false, vec![]);
        assert_eq!(looks(vec![old(), new()]), nothing_yet);
        let mut proving = new();
        proving.0.update.is_proving = true;
        assert_eq!(looks(vec![proving, new()]), nothing_yet);

        let mut off = old();
        off.0.online = false;
        let blocked = |by: Blocked| (old().0, Some(by));
        let all = vec![
            new(),
            off,
            blocked(Blocked::CantReplaceItself),
            blocked(Blocked::OnlyTakesReleases),
            blocked(Blocked::NothingForIt),
            blocked(Blocked::WaitsForTheNext),
        ];
        let (is_done, said) = looks(all);
        assert!(is_done, "{said:?}");
        let parts = [
            "your gateway, runs",
            "is off",
            "can't replace its own file",
            "only takes releases",
            "has nothing for this device",
            "with your next build",
        ];
        assert_eq!(said.len(), parts.len(), "{said:?}");
        for (said, part) in said.iter().zip(parts) {
            assert!(said.contains(part), "{said}");
        }
        let mut restarts = old();
        (restarts.0.online, restarts.0.update.is_restarting) = (false, true);
        let from_a_newer_gateway = blocked(Blocked::Unknown);
        for goes_on in [old(), restarts, from_a_newer_gateway] {
            assert!(!looks(vec![new(), goes_on]).0);
        }
    }

    #[test]
    fn a_part_is_read_from_the_file_where_its_needed() {
        let run = tokio::runtime::Runtime::new().unwrap();
        run.block_on(async {
            let folder = meh_testing::TestDir::new();
            let path = folder.join("part");
            let bytes: Vec<u8> = (0..PART + 9).map(|at| (at % 251) as u8).collect();
            std::fs::write(&path, &bytes).unwrap();
            let mut file = File::open(&path).await.unwrap();
            let size = bytes.len() as u64;
            for (at, its) in [(PART, &bytes[PART..]), (0, &bytes[..PART])] {
                let read = part(&mut file, at as u64, size).await.unwrap();
                assert_eq!(meh_link::build::unpack(&read.0).unwrap(), its);
            }
        });
    }
}
