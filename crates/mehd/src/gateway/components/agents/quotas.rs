use super::store;
use crate::gateway::{Result, Step};
use meh_link::api::News;
use meh_proto::{id::ProfileId, quota::Reading};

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
    let mut held = step.index().quotas.get(&profile).cloned();
    let held_now = held.get_or_insert_default();
    for new in readings {
        let is_it = |it: &&mut Reading| it.limit == new.limit && it.window == new.window;
        match held_now.iter_mut().find(is_it) {
            Some(old) if old.as_of_ms > new.as_of_ms => {}
            Some(old) => *old = new,
            None => held_now.push(new),
        }
    }
    let readings = held.unwrap_or_default();
    store::put_quota(step.tx(), profile, &readings)?;
    step.show(News::Quota { profile, readings });
    Ok(())
}
