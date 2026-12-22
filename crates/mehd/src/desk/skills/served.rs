use super::{
    KEEP_UNUSED,
    kept::{Held, Kept, forget_unused},
    offered::{OfRepository, Offered, folder_of},
};
use crate::{
    connectors::{Serving, services},
    desk::Desk,
    packs::Pack,
    words::say,
};
use meh_proto::id::ThreadId;
use std::{collections::BTreeSet, fs, io, path::PathBuf};

const MOST_KEPT: u64 = 1024 * 1024 * 1024;
const IN_ITS_FILES: &str = "skills";
const REPOSITORIES: &str = "repositories";

impl Desk {
    fn kept_from_elsewhere(&self) -> PathBuf {
        self.0.home.0.join("skills/served")
    }

    pub fn keeps_skills_of(&self, serving: &Serving) -> io::Result<Kept> {
        Kept::in_folder(self.kept_from_elsewhere().join(folder_of(serving)))
    }

    pub fn skill_held_by(&self, thread: ThreadId, its: &Offered) -> Held {
        let own = self.home().files().of(thread).join(IN_ITS_FILES);
        Held::in_folder(own.join(its.folder()), its.name())
    }

    pub async fn pack_with(&self, its: &OfRepository) -> Result<Pack, String> {
        let kept = Kept::in_folder(self.kept_from_elsewhere().join(REPOSITORIES));
        let (kept, sum) = (kept.map_err(say)?, its.sum.clone());
        let look = meh_telemetry::blocking(move || (kept.pack(&sum), kept, sum));
        let (pack, kept, sum) = look.await.map_err(say)?;
        if let Some(pack) = pack {
            return Ok(pack);
        }
        let way = self
            .way()
            .ok_or("this device isn't connected to the gateway")?;
        let sent = way.skills(&sum).await?;
        let keep = meh_telemetry::blocking(move || kept.keep_pack(&sum, &sent));
        keep.await.map_err(say)?.map_err(say)
    }

    pub(super) fn forget_served(&self) -> io::Result<()> {
        let Some(state) = self.heard_state() else {
            return Ok(());
        };
        let connectors = state.connectors.iter();
        let connectors = connectors.map(|(id, its)| Serving::connector(*id, its));
        let there = connectors.chain(services(&state));
        let there = there.map(|its| folder_of(&its));
        let there: BTreeSet<_> = there.chain([REPOSITORIES.to_owned()]).collect();
        let folders = match fs::read_dir(self.kept_from_elsewhere()) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            folders => folders?,
        };
        let mut stay = vec![];
        for folder in folders {
            let folder = folder?;
            let is_there = folder
                .file_name()
                .to_str()
                .is_some_and(|it| there.contains(it));
            match is_there {
                true => stay.push(folder.path()),
                false => fs::remove_dir_all(folder.path())?,
            }
        }
        forget_unused(&stay, KEEP_UNUSED, MOST_KEPT)
    }
}
