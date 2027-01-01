use super::devices::ServiceStatus;
use crate::shared::permissions::AskedBy;
use meh_link::{
    api::Index,
    placement::would_be_chosen,
    shared::{State, ToolOwner},
};
use meh_proto::{
    extension::{ExtensionId, name_of, ours_in},
    id::ThreadId,
    thread::ThreadTarget,
};

pub const NEEDS_SIGN_IN: &str = "it needs a sign-in first, under Settings > Extensions";
const NOT_USED_HERE: &str = "it isn't used in this project. That's under Settings > Extensions";
const NOT_USED_IN_SPACE: &str =
    "it isn't used in this space or its linked projects. That's under Settings > Extensions";
const OFF_ON_ITS_DEVICE: &str =
    "it's off for this thread's device. That's under Settings > Extensions";
const NOT_ON_ITS_DEVICE: &str =
    "it doesn't work on this thread's device, which has another operating system";
const NEEDS_SETUP: &str = "it needs setup first, under Settings > Extensions";

fn is_only_used_elsewhere(settings: &State, target: ThreadTarget, extension: &str) -> bool {
    let id = extension.parse::<ExtensionId>().ok();
    let Some(used_in) = id.and_then(|id| settings.used_in(ToolOwner::Extension(id))) else {
        return false;
    };
    let Some(group) = settings.group_of(target) else {
        return true;
    };
    let is_known_here = match group {
        Some(group) => {
            let group = Some(group);
            let mut beside = settings.projects.iter();
            used_in.has_chats_in(group)
                || used_in.has_projects_in(group)
                || beside
                    .any(|(id, its)| its.group.as_ref() == group && settings.uses(*id, extension))
        }
        None if target.chat().is_some() => used_in.has_chats_in(None),
        None => used_in.has_projects_in(None) || settings.uses(target, extension),
    };
    !used_in.is_nowhere() && !is_known_here
}

pub fn is_hidden(settings: &State, target: ThreadTarget, name: &str) -> bool {
    let mut all = settings.extensions.keys();
    all.any(|id| {
        name_of(id) == name && settings.has_on(id) && is_only_used_elsewhere(settings, target, id)
    })
}

fn needs_sign_in(before: &Index, settings: &State, extension: &str) -> bool {
    let kept = settings.extensions.get(extension);
    let Some(account) = kept.and_then(|kept| kept.account()) else {
        return false;
    };
    let id = extension.parse::<ExtensionId>().ok();
    let is_the_same = before.state.installation(extension) == settings.installation(extension);
    let status = id.filter(|_| is_the_same && before.state.has_on(extension));
    match status.and_then(|id| ServiceStatus::for_extension(before, id)) {
        Some(status) => status.sign_in_prompt.is_some() && account.can_sign_in(),
        None => account.can_sign_in(),
    }
}

fn is_on_its_device(index: &Index, settings: &State, thread: ThreadId, extension: &str) -> bool {
    let device = index.threads.get(&thread).map(|its| its.worker);
    device.is_none_or(|device| would_be_chosen(index, settings.runs_on(extension), device))
}

fn fits_its_device(index: &Index, settings: &State, thread: ThreadId, extension: &str) -> bool {
    let kept = settings.extensions.get(extension);
    let ours = kept.and_then(|kept| ours_in(&kept.manifest).ok());
    let platform = ours.and_then(|ours| ours.server.platform);
    let device = index.threads.get(&thread).map(|its| its.worker);
    let device = device.and_then(|id| index.workers.get(&id));
    let both = platform.zip(device);
    both.is_none_or(|(platform, device)| platform.fits(&device.system))
}

pub fn has_it_there(index: &Index, settings: &State, by: AskedBy, extension: &str) -> bool {
    settings.uses(by.target, extension)
        && is_on_its_device(index, settings, by.thread, extension)
        && fits_its_device(index, settings, by.thread, extension)
}

pub fn whats_missing(
    before: &Index,
    settings: &State,
    extension: &str,
    by: Option<AskedBy>,
) -> Option<&'static str> {
    let is_used = |by: AskedBy| match extension.parse::<ExtensionId>() {
        Ok(id) if settings.used_in(ToolOwner::Extension(id)).is_some() => {
            settings.uses(by.target, extension)
        }
        _ => true,
    };
    if let Some(by) = by.filter(|by| !is_used(*by)) {
        return Some(match by.target.space() {
            Some(_) => NOT_USED_IN_SPACE,
            None => NOT_USED_HERE,
        });
    }
    if !by.is_none_or(|by| is_on_its_device(before, settings, by.thread, extension)) {
        return Some(OFF_ON_ITS_DEVICE);
    }
    if !by.is_none_or(|by| fits_its_device(before, settings, by.thread, extension)) {
        return Some(NOT_ON_ITS_DEVICE);
    }
    needs_sign_in(before, settings, extension).then_some(NEEDS_SIGN_IN)
}

pub fn state_for_agents(index: &Index, by: AskedBy, extension: &str) -> String {
    let missing = whats_missing(index, &index.state, extension, Some(by));
    let setup = index
        .extension(extension)
        .needs_setup
        .then_some(NEEDS_SETUP);
    match missing.or(setup) {
        Some(missing) => format!("on, but {missing}"),
        None => "on".to_owned(),
    }
}
