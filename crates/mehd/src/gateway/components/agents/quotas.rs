use super::store;
use crate::gateway::{Result, Step};
use meh_link::api::News;
use meh_proto::{
    id::ProfileId,
    quota::{Reading, keep_newest},
};

pub fn forget(step: &Step, profiles: &[ProfileId]) -> Result<()> {
    for profile in profiles {
        store::forget_quota(step.tx(), *profile)?;
    }
    Ok(())
}

pub fn quota_read(step: &mut Step, profile: ProfileId, readings: Vec<Reading>) -> Result<()> {
    if !step.settings().profiles.contains_key(&profile) {
        return Ok(());
    }
    let before = step.index().quotas.get(&profile);
    let mut now = before.cloned().unwrap_or_default();
    keep_newest(&mut now, readings);
    if before == Some(&now) {
        return Ok(());
    }
    let readings = now;
    store::put_quota(step.tx(), profile, &readings)?;
    step.show(News::Quota { profile, readings });
    Ok(())
}
