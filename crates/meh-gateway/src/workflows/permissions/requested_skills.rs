use super::{changes::handler_of, found, note, refused};
use crate::{
    Gateway, Result,
    components::skills::{AddSkills, review_requested, review_requested_file},
    shared::{
        access::Caller,
        permissions::{GuardedAction as _, skill_of_a_request},
    },
};
use meh_daemon_common::packs::{copy::Copy, listed::Version};
use meh_link::{
    api::{
        connector_skills::{SkillFile, SkillToReview},
        permissions::{PermissionState, ReadRequestedSkill, ReadRequestedSkillFile},
    },
    shared::SkillOrigin,
};
use meh_proto::id::PermissionId;

const NOTHING_TO_READ: &str = "there's nothing to read";

struct Requested {
    from: SkillOrigin,
    is: Version,
    copy: Copy,
}

async fn requested(
    gateway: &Gateway,
    caller: &Caller,
    (permission, id, sum): (PermissionId, &str, &str),
) -> Result<Requested> {
    let (from, is, kept) = gateway.with(|core| {
        let view = core.view();
        let request = found(&view, permission)?;
        let nothing = || refused(NOTHING_TO_READ);
        let kind = handler_of(&request).ok_or_else(nothing)?;
        view.admits_all(caller, kind.scopes)?;
        if request.state() != PermissionState::Waiting {
            return Err(refused(note(&request)));
        }
        if request.action() != AddSkills::NAME {
            return Err(nothing());
        }
        let action = serde_json::from_value::<AddSkills>(request.values().clone());
        let action = action.map_err(|_| nothing())?;
        let is = action.version(id).filter(|is| is.sum == sum);
        let is = is.ok_or_else(nothing)?.clone();
        let kept = view.read(|db| skill_of_a_request(db, permission, sum))?;
        Ok((action.from().clone(), is, kept.ok_or_else(nothing)?))
    })?;
    let sum = is.sum.clone();
    let copy = meh_telemetry::blocking(move || Copy::read(&kept, &sum)).await;
    let copy = copy.map_err(|error| refused(error.to_string()))?;
    let copy = copy.map_err(|error| refused(error.to_string()))?;
    Ok(Requested { from, is, copy })
}

pub async fn read_requested_skill(
    gateway: Gateway,
    caller: Caller,
    asked: ReadRequestedSkill,
) -> Result<SkillToReview> {
    let ReadRequestedSkill {
        permission,
        id,
        sum,
    } = asked;
    let its = requested(&gateway, &caller, (permission, &id, &sum)).await?;
    review_requested(&gateway, (&its.from, &its.is), its.copy).await
}

pub async fn read_requested_skill_file(
    gateway: Gateway,
    caller: Caller,
    asked: ReadRequestedSkillFile,
) -> Result<SkillFile> {
    let ReadRequestedSkillFile {
        permission,
        id,
        sum,
        path,
    } = asked;
    let its = requested(&gateway, &caller, (permission, &id, &sum)).await?;
    review_requested_file(&gateway, &its.from, &its.copy, &path).await
}
