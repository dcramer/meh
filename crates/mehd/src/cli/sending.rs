use super::{
    devices,
    out::Out,
    reach::{self, Reach},
    updates::own,
};
use crate::{
    problem::{Problem, Result},
    update,
};
use meh_link::{
    api::{
        BuildPart, BuildTaken, News, OfferBuilds, Offered, WorkerInfo, devices::FollowNews,
        for_worker,
    },
    build::{Build, MOST_REPEATS, PART, pack},
    pairing::Bytes,
    release::name as version_name,
};
use meh_proto::id::DeviceId;
use serde_json::json;
use std::{io::SeekFrom, path::Path, time::Duration};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncSeekExt},
};

const LONG_ENOUGH: Duration = Duration::from_secs(10 * 60);

async fn part(file: &mut File, at: u64, size: u64, pack_it: bool) -> Result<Bytes> {
    file.seek(SeekFrom::Start(at)).await?;
    let left = size.saturating_sub(at).min(PART as u64);
    let mut bytes = vec![0; usize::try_from(left).unwrap_or(PART)];
    file.read_exact(&mut bytes).await?;
    Ok(Bytes(match pack_it {
        true => pack(&bytes)?,
        false => bytes,
    }))
}

async fn give(reach: &Reach, id: DeviceId, build: &Build, from: &Path) -> Result<()> {
    let offer = OfferBuilds {
        builds: vec![build.clone()],
        asked_for: Some(id),
    };
    let Offered { wants } = reach.post("/v1/builds", &offer).await?;
    if wants.is_empty() {
        return Ok(());
    }
    let mut file = File::open(from).await?;
    let (mut at, mut repeats) = (0, 0);
    while at < build.size {
        let bytes = part(&mut file, at, build.size, true).await?;
        let packed = true;
        let part = BuildPart { at, bytes, packed };
        let taken: BuildTaken = reach
            .post(&format!("/v1/builds/{}", build.sum), &part)
            .await?;
        repeats += u32::from(taken.at <= at);
        if repeats > MOST_REPEATS {
            return Err("your gateway didn't take all of it. Try again".into());
        }
        at = taken.at;
    }
    Ok(())
}

async fn send_directly(reach: &Reach, build: &Build, from: &Path) -> Result<()> {
    let gateway = reach.gateway();
    let info = reach.index.workers.get(&gateway);
    let running = info.and_then(|info| info.update.build.as_ref());
    let packed = running.is_some_and(|running| running.unpacks);
    let begin = for_worker::TakeBuild {
        build: build.clone(),
    };
    reach.worker(gateway, begin).await?;
    let mut file = File::open(from).await?;
    let mut at = 0;
    while at < build.size {
        let bytes = part(&mut file, at, build.size, packed).await?;
        let take = for_worker::TakePart { at, bytes, packed };
        reach.worker(gateway, take).await?;
        at += PART as u64;
    }
    Ok(())
}

async fn follow(reach: &Reach, id: DeviceId, sum: &str) -> Result<Option<DeviceId>> {
    let mut news = reach.follow(FollowNews::default()).await?;
    let (mut handout, mut info) = (None, WorkerInfo::default());
    loop {
        match news.next().await.map_err(|error| error.to_string())? {
            News::All { index } => {
                let mut index = *index;
                handout = index.handouts.unwrap_or_default().remove(&id);
                info = index.workers.remove(&id).unwrap_or_default();
            }
            News::Handouts { mut handouts } => handout = handouts.remove(&id),
            News::Worker { worker, info: its } if worker == id => info = *its,
            _ => continue,
        }
        if let Some(new) = info.update.next.as_ref().filter(|new| new.sum == sum) {
            return match new.failure(false) {
                Some(failure) => Err(failure.into()),
                None => Ok(None),
            };
        }
        if info
            .update
            .build
            .as_ref()
            .is_some_and(|running| running.sum == sum)
        {
            return Ok(None);
        }
        if let Some(problem) = handout.as_ref().and_then(|it| it.problem.clone()) {
            return Err(problem.into());
        }
        if let Some(after) = handout.as_ref().and_then(|it| it.after) {
            return Ok(Some(after));
        }
    }
}

pub async fn send(device: Option<&str>, from: &Path, out: Out) -> Result<()> {
    let build = update::build_at(from).await.map_err(|error| {
        let file = from.display();
        Problem::from(format!("{file} can't be used: {error}"))
    })?;
    let reach = reach::connect().await?;
    let id = match device {
        Some(name) => reach.device(name)?,
        None => own(&reach)?,
    };
    let name = reach.device_name(id);
    let info = reach.index.workers.get(&id).cloned().unwrap_or_default();
    if !info.online {
        return Err(devices::is_offline(&name, &info));
    }
    let shown = version_name(&build.version);
    let running = info.update.build.as_ref();
    let is_running = running.is_some_and(|running| running.sum == build.sum);
    let installs = "installs it once nothing's running";
    if is_running {
        out.say(format!("{name} runs {shown} already."));
    } else if reach.index.handouts.is_none() {
        if id != reach.gateway() {
            let gateway = reach.device_name(reach.gateway());
            let first = format!("your gateway has to be updated before {name}");
            return Err(Problem::from(first).hint(format!("meh update {gateway} --from <mehd>")));
        }
        send_directly(&reach, &build, from).await?;
        out.say(format!("{name} has {shown}, and {installs}."));
    } else {
        give(&reach, id, &build, from).await?;
        let followed = tokio::time::timeout(LONG_ENOUGH, follow(&reach, id, &build.sum)).await;
        out.say(match followed {
            Ok(Ok(Some(after))) => {
                let after = reach.device_name(after);
                format!("Your gateway has {shown}. {name} gets it after {after}, and {installs}.")
            }
            Ok(Ok(None)) => format!("{name} has {shown}, and {installs}."),
            Ok(Err(problem)) => return Err(problem),
            Err(_) => format!("Your gateway has {shown}. {name} gets it, and {installs}."),
        });
    }
    let version = &build.version;
    out.data(&json!({"device": id, "name": name, "version": version, "sent": !is_running}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_is_read_from_the_file_where_its_needed() {
        let run = tokio::runtime::Runtime::new().unwrap();
        run.block_on(async {
            let folder = meh_testing::Folder::new();
            let path = folder.join("part");
            let bytes: Vec<u8> = (0..PART + 9).map(|at| (at % 251) as u8).collect();
            std::fs::write(&path, &bytes).unwrap();
            let mut file = File::open(&path).await.unwrap();
            let size = bytes.len() as u64;
            let last = part(&mut file, PART as u64, size, false).await.unwrap();
            assert_eq!(last.0, bytes[PART..]);
            let first = part(&mut file, 0, size, true).await.unwrap();
            assert_eq!(meh_link::build::unpack(&first.0).unwrap(), bytes[..PART]);
        });
    }
}
