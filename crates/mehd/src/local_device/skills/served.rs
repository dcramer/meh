use super::{
    offered::Offered,
    storage::{FileDiffs, SkillArchiveCache, SkillFile, materialize_skill_dir},
};
use crate::local_device::LocalDevice;
use meh_daemon_common::{
    formatting::error_string,
    packs::{Saved, copy::Copy},
};
use meh_link::api::{gateway_rpc::GivenSkill, mismatches::Mismatch};
use meh_proto::id::ThreadId;
use std::{io, path::PathBuf};

const MAX_ARCHIVE_CACHE_BYTES: u64 = 1024 * 1024 * 1024;
const IN_ITS_FILES: &str = "skills";

impl LocalDevice {
    fn skill_archive_cache(&self) -> io::Result<SkillArchiveCache> {
        SkillArchiveCache::open(self.0.home.0.join("skills/served"))
    }

    pub fn materialize_skill(
        &self,
        thread: ThreadId,
        its: &Offered,
        files: &[SkillFile],
    ) -> io::Result<PathBuf> {
        let own = self.home().files().of(thread).join(IN_ITS_FILES);
        let GivenSkill {
            from, name, sum, ..
        } = &its.is;
        let mut puts_back = None;
        let differs = |found: FileDiffs| {
            let mut what = Mismatch::of_files(from.clone(), name, found.files);
            if let Mismatch::Files {
                text, thread: of, ..
            } = &mut what
            {
                (*text, *of) = (found.text, Some(thread));
            }
            puts_back = Some(self.puts_back(what));
        };
        let place = materialize_skill_dir(&own.join(its.folder()), (name, sum), files, differs)?;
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
        let (cache, sum) = (
            self.skill_archive_cache().map_err(error_string)?,
            its.sum.clone(),
        );
        let look = meh_telemetry::blocking(move || (cache.read(&sum), cache, sum));
        let (copy, cache, sum) = look.await.map_err(error_string)?;
        match copy {
            Saved::AsItWas(copy) => return Ok(copy),
            Saved::Differs => self.found_a_mismatch(Mismatch::Copy {
                from: its.from.clone(),
                name: Some(its.name.clone()),
            }),
            Saved::Lacks => {}
        }
        let sent = self.sent_as(&sum).await?;
        let store = meh_telemetry::blocking(move || cache.store(&sum, &sent));
        store.await.map_err(error_string)?.map_err(error_string)
    }

    pub(super) async fn forget_served(&self) -> io::Result<()> {
        let cache = self.skill_archive_cache()?;
        let known = self.0.skills.known.lock().unwrap().clone();
        let given = known.given.into_iter().map(|its| its.sum).collect();
        let forgets = meh_telemetry::blocking(move || cache.prune(&given, MAX_ARCHIVE_CACHE_BYTES));
        forgets.await.map_err(io::Error::other).flatten()
    }
}
