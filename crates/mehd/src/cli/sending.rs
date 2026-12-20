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
        Index, News,
        updates::{Failing, GiveBuildPart, OfferBuilds, Updating},
    },
    build::{Build, MOST_REPEATS, PART, pack},
    client::{ClientError, Stream},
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

async fn part(file: &mut File, at: u64, size: u64) -> Result<Bytes> {
    file.seek(SeekFrom::Start(at)).await?;
    let left = size.saturating_sub(at).min(PART as u64);
    let mut bytes = vec![0; usize::try_from(left).unwrap_or(PART)];
    file.read_exact(&mut bytes).await?;
    Ok(Bytes(pack(&bytes)?))
}

async fn give(reach: &Reach, id: DeviceId, build: &Build, from: &Path) -> Result<()> {
    let offer = OfferBuilds {
        builds: vec![build.clone()],
        asked_for: Some(id),
    };
    let offered = reach.ask(offer).await?;
    if offered.wants.is_empty() {
        return Ok(());
    }
    let mut file = File::open(from).await?;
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
            return Err("your gateway didn't take all of it. Try again".into());
        }
        at = taken.at;
    }
    Ok(())
}

async fn follow(mut news: Stream<News>, id: DeviceId, sum: &str) -> Result<Option<DeviceId>> {
    let mut index = Index::default();
    let mut before = None;
    loop {
        match news.next().await {
            Ok(news) => index.apply(news),
            Err(ClientError::Unreadable(_)) => continue,
            Err(error) => return Err(error.to_string().into()),
        }
        let Some(update) = index.workers.get(&id).map(|info| &info.update) else {
            continue;
        };
        if let Some(new) = update.next.as_ref().filter(|new| new.sum == sum) {
            return match Updating::by_itself(new, false).failure() {
                Some(failure) => Err(failure.into()),
                None => Ok(None),
            };
        }
        let runs_it = update.build.as_ref().is_some_and(|its| its.sum == sum);
        let now = index.update_of(id).map(|update| update.is);
        if matches!(now, Some(Updating::Restarting { .. })) || runs_it {
            return Ok(None);
        }
        if *before.get_or_insert_with(|| now.clone()) == now {
            continue;
        }
        before = Some(None);
        match now {
            Some(Updating::Failed {
                how: Failing::NotSent,
                why,
                ..
            }) => return Err(why.into()),
            Some(Updating::Waits { after, .. }) if after.is_some() => return Ok(after),
            _ => {}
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
    let its = reach.index.device(id);
    if !its.is_online() {
        return Err(devices::isnt_there(&name, &its));
    }
    let info = reach.index.workers.get(&id).cloned().unwrap_or_default();
    let shown = version_name(&build.version);
    let running = info.update.build.as_ref();
    let is_running = running.is_some_and(|running| running.sum == build.sum);
    let installs = "installs it right away";
    if is_running {
        out.say(format!("{name} runs {shown} already."));
    } else {
        let news = reach.news_if_it_tells().await?;
        give(&reach, id, &build, from).await?;
        let followed = match news {
            Some(news) => {
                let following = follow(news, id, &build.sum);
                tokio::time::timeout(LONG_ENOUGH, following).await.ok()
            }
            None => None,
        };
        out.say(match followed {
            Some(Ok(Some(after))) => {
                let after = reach.device_name(after);
                format!("Your gateway has {shown}. {name} gets it after {after}, and {installs}.")
            }
            Some(Ok(None)) => format!("{name} has {shown}, and {installs}."),
            Some(Err(problem)) => return Err(problem),
            None => format!("Your gateway has {shown}. {name} gets it, and {installs}."),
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
            for (at, its) in [(PART, &bytes[PART..]), (0, &bytes[..PART])] {
                let read = part(&mut file, at as u64, size).await.unwrap();
                assert_eq!(meh_link::build::unpack(&read.0).unwrap(), its);
            }
        });
    }
}
