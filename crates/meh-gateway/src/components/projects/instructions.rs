use super::asks;
use crate::{Gateway, GatewayError, Result, shared::access::Caller};
use meh_link::{
    api::{
        Index, WorkerCommand,
        connector_skills::{SkillFile, SkillToReview},
        gateway_rpc,
        project_guide::{GetGuideFile, GetGuidePart, GetProjectGuide, ProjectGuide},
        worker_commands::{ReadGuide, ReadGuideFile, ReadGuidePart},
    },
    rpc::RpcRequest,
};
use meh_proto::id::{DeviceId, ProjectId};

pub(super) const MOST_ASKED: usize = 3;

pub(super) fn who_have_it(index: &Index, project: ProjectId) -> Result<(Vec<DeviceId>, DeviceId)> {
    let have_it = index.workers.iter();
    let mut have_it = have_it
        .filter(|(_, info)| info.projects.has.contains(&project))
        .peekable();
    let any = have_it.peek().is_some();
    let online = have_it.filter(|(_, info)| info.online);
    let online = online.map(|(device, _)| *device).take(MOST_ASKED);
    let mut online: Vec<_> = online.collect();
    let last = online.pop().ok_or_else(|| {
        let why = match any {
            true => "every device with that project is offline",
            false => "no device has that project yet",
        };
        GatewayError::Worker(why.into())
    })?;
    Ok((online, last))
}

async fn reads<R>(
    gateway: Gateway,
    caller: Caller,
    project: ProjectId,
    asked: R,
) -> Result<R::Reply>
where
    R: RpcRequest + Into<WorkerCommand> + Clone,
{
    let ask = async |device| {
        let command = asked.clone().into();
        let what = gateway_rpc::Worker { command }.into();
        asks::<R>(&gateway, &caller, device, None, what).await
    };
    let (others, last) = gateway.with(|core| who_have_it(core.view().index(), project))?;
    for device in others {
        if let Ok(answer) = ask(device).await {
            return Ok(answer);
        }
    }
    ask(last).await
}

pub(super) async fn get_guide(
    gateway: Gateway,
    caller: Caller,
    asked: GetProjectGuide,
) -> Result<ProjectGuide> {
    let GetProjectGuide { project } = asked;
    reads(gateway, caller, project, ReadGuide { project }).await
}

pub(super) async fn get_guide_part(
    gateway: Gateway,
    caller: Caller,
    asked: GetGuidePart,
) -> Result<SkillToReview> {
    let GetGuidePart { project, sum, path } = asked;
    let read = ReadGuidePart { project, sum, path };
    reads(gateway, caller, project, read).await
}

pub(super) async fn get_guide_file(
    gateway: Gateway,
    caller: Caller,
    asked: GetGuideFile,
) -> Result<SkillFile> {
    let GetGuideFile {
        project,
        sum,
        path,
        file,
    } = asked;
    let read = ReadGuideFile {
        project,
        sum,
        path,
        file,
    };
    reads(gateway, caller, project, read).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_thats_on_and_has_the_project_is_asked() {
        let project = ProjectId::made_at(1);
        let mut index = Index::default();
        let why = |index: &Index| who_have_it(index, project).unwrap_err().to_string();
        assert!(why(&index).contains("no device"));
        for (at, online, has) in [(1, true, false), (2, false, true)] {
            let info = index.workers.entry(DeviceId::made_at(at)).or_default();
            info.online = online;
            info.projects.has.extend(has.then_some(project));
        }
        assert!(why(&index).contains("is off"));
        let on = DeviceId::made_at(3);
        let info = index.workers.entry(on).or_default();
        info.online = true;
        info.projects.has.insert(project);
        assert_eq!(who_have_it(&index, project).unwrap(), (vec![], on));
        let its = index.workers[&on].clone();
        let others = [4, 5, 6].map(DeviceId::made_at);
        index.workers.extend(others.map(|id| (id, its.clone())));
        let asked = who_have_it(&index, project).unwrap();
        assert_eq!(asked, (vec![on, others[0]], others[1]));
    }
}
