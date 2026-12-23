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
    let before = step.index().quotas.get(&profile);
    let mut now = before.cloned().unwrap_or_default();
    keep_newest(&mut now, readings);
    quota_is(step, profile, now)
}

pub(super) fn quota_is(step: &mut Step, profile: ProfileId, readings: Vec<Reading>) -> Result<()> {
    let is_there = step.settings().profiles.contains_key(&profile);
    if !is_there || step.index().quotas.get(&profile) == Some(&readings) {
        return Ok(());
    }
    store::put_quota(step.tx(), profile, &readings)?;
    step.show(News::Quota { profile, readings });
    Ok(())
}
