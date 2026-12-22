use super::{State, channel_of, fleet, sets::Held};
use crate::gateway::{Gateway, Result, View, shared::access::Caller};
use meh_link::{
    api::updates::{GetBuildPart, GetBuildsToJoin},
    build::{Build, PART},
    pairing::Bytes,
};
use std::io::SeekFrom;
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncSeekExt},
};

fn runs_for_sure<'a>(view: &'a View) -> Option<&'a Held> {
    let running = view.mine::<State>().sets.running.as_ref();
    running.filter(|held| fleet(view).is_what_the_gateway_runs(held))
}

pub async fn builds_to_join(
    gateway: Gateway,
    _: Caller,
    _: GetBuildsToJoin,
) -> Result<Option<Vec<Build>>> {
    Ok(gateway.with(|core| {
        let view = core.view();
        let channel = channel_of(&view.index().state);
        let held = runs_for_sure(&view)?;
        let files = held.set.mehds();
        Some(files.filter_map(|file| held.build(file, channel)).collect())
    }))
}

pub async fn build_part(
    gateway: Gateway,
    _: Caller,
    GetBuildPart { sum, at }: GetBuildPart,
) -> Result<Option<Bytes>> {
    let file = gateway.with(|core| {
        let view = core.view();
        let state = view.mine::<State>();
        let held = runs_for_sure(&view)?;
        let mut files = held.set.mehds();
        let file = files.find(|file| held.set.sum_of(file) == Some(sum.as_str()))?;
        let build = held.build(file, channel_of(&view.index().state))?;
        state.sets.file_of(&build)
    });
    let Some(file) = file else { return Ok(None) };
    let mut file = File::open(file).await?;
    file.seek(SeekFrom::Start(at)).await?;
    let mut bytes = vec![];
    file.take(PART as u64).read_to_end(&mut bytes).await?;
    Ok(Some(Bytes(bytes)))
}
