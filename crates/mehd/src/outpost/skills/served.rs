use super::{
    kept::{Differing, File, Kept, lay_out},
    offered::Offered,
};
use crate::{
    formatting::error_string,
    outpost::Outpost,
    packs::{Saved, copy::Copy},
};
use meh_link::api::{mismatches::Mismatch, order::GivenSkill};
use meh_proto::id::ThreadId;
use std::{io, path::PathBuf};

const MOST_KEPT: u64 = 1024 * 1024 * 1024;
const IN_ITS_FILES: &str = "skills";

impl Outpost {
    fn keeps_skills(&self) -> io::Result<Kept> {
        Kept::in_folder(self.0.home.0.join("skills/served"))
    }

    pub fn lays_out(&self, thread: ThreadId, its: &Offered, files: &[File]) -> io::Result<PathBuf> {
        let own = self.home().files().of(thread).join(IN_ITS_FILES);
        let GivenSkill {
            from, name, sum, ..
        } = &its.is;
        let mut puts_back = None;
        let differs = |found: Differing| {
            let mut what = Mismatch::of_files(from.clone(), name, found.files);
            if let Mismatch::Files {
                text, thread: of, ..
            } = &mut what
            {
                (*text, *of) = (found.text, Some(thread));
            }
            puts_back = Some(self.puts_back(what));
        };
        let place = lay_out(&own.join(its.folder()), (name, sum), files, differs)?;
        if let Some(put) = puts_back {
            put.worked();
        }
        Ok(place)
    }

    async fn sent_as(&self, sum: &str) -> Result<Vec<u8>, String> {
        let gateway_client = self
            .gateway_client()
            .ok_or("this device isn't connected to the gateway")?;
        gateway_client.download_skills(sum).await
    }

    pub async fn copy_of(&self, its: &GivenSkill) -> Result<Copy, String> {
        let (kept, sum) = (self.keeps_skills().map_err(error_string)?, its.sum.clone());
        let look = meh_telemetry::blocking(move || (kept.copy(&sum), kept, sum));
        let (copy, kept, sum) = look.await.map_err(error_string)?;
        match copy {
            Saved::AsItWas(copy) => return Ok(copy),
            Saved::Differs => self.found_a_mismatch(Mismatch::Copy {
                from: its.from.clone(),
                name: Some(its.name.clone()),
            }),
            Saved::Lacks => {}
        }
        let sent = self.sent_as(&sum).await?;
        let keep = meh_telemetry::blocking(move || kept.keep(&sum, &sent));
        keep.await.map_err(error_string)?.map_err(error_string)
    }

    pub(super) async fn forget_served(&self) -> io::Result<()> {
        let kept = self.keeps_skills()?;
        let known = self.0.skills.known.lock().unwrap().clone();
        let given = known.given.into_iter().map(|its| its.sum).collect();
        let forgets = meh_telemetry::blocking(move || kept.only(&given, MOST_KEPT));
        forgets.await.map_err(io::Error::other).flatten()
    }
}
