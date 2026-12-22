use super::{
    ANSWERS_WITHIN, SHEET,
    answer::{Read, Told},
    asked::Asked,
};
use crate::{
    desk::{
        Desk,
        skills::{
            kept::Held,
            offered::{OfRepository, Offered},
        },
    },
    mcp::skills::{Served, is_a_program},
    packs::Pack,
};
use meh_proto::id::ThreadId;
use tokio::time::timeout;

const GONE: &str = "its repository doesn't have that skill any more";

pub async fn reads(
    desk: &Desk,
    thread: ThreadId,
    its: OfRepository,
    asked: Asked,
) -> Result<Told, String> {
    let pack = timeout(ANSWERS_WITHIN, desk.pack_with(&its)).await;
    let pack = pack.map_err(|_| "the gateway took too long to send it. Try again")??;
    let its = Offered::Repository(its);
    let held = desk.skill_held_by(thread, &its);
    let puts = meh_telemetry::blocking(move || puts(&held, &its, pack, &asked));
    puts.await.map_err(|error| error.to_string())?
}

fn puts(held: &Held, its: &Offered, mut pack: Pack, asked: &Asked) -> Result<Told, String> {
    let content = pack.skills.remove(its.name()).ok_or(GONE)?;
    let sizes = content
        .iter()
        .map(|(path, file)| (&**path, &*file.content.0));
    let entry = Served::of_files(its.name(), sizes);
    let files = entry.files()?;
    let loads = asked.is_for_the_skill_itself() || held.entry().as_ref() != Some(&entry);
    let said = |error: std::io::Error| error.to_string();
    let mut there = held.checked(&entry).map_err(said)?.there;
    for file in &files {
        if there.insert(file.path.clone()) {
            let packed = &content[&file.path];
            let runs = packed.is_program || is_a_program(&packed.content.0);
            held.put(&entry, file, &packed.content.0, runs)
                .map_err(said)?;
        }
    }
    held.holds(&entry).map_err(said)?;
    let mut wanted = asked.finds(&files);
    if loads {
        wanted.paths.insert(SHEET.to_owned());
    }
    let read = Read {
        from: its.from(),
        all: files.iter().map(|file| file.path.clone()).collect(),
        there,
        loads,
        wanted,
        why_not: None,
        place: held.place(&entry),
    };
    read.told().map_err(said)
}
