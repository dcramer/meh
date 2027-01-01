use crate::{
    icons, panel::space::shown_space, profiles, search_results::Icons, thread_menu, usage,
};
use meh_client::{
    client_state::ClientState, compose, devices, limits, project_name, pull_request::Together,
    questions, sidebar, spaces, system,
};
use meh_link::api::{Index, Listed, profiles::Room};
use meh_phone_api::{ArchiveQuestion, SpaceInfo, ThreadInfo};
use meh_proto::id::{DeviceId, ThreadId};
use std::collections::{BTreeMap, BTreeSet};

const EMPTY_SPACE_PROMPT: &str = "What should we work on?";

pub fn device_icon(index: &Index, device: DeviceId) -> &'static str {
    system::device_icon(index, device, system::System::of(index, device))
}

pub fn is_hidden(index: &Index, thread: ThreadId) -> bool {
    let listed = index.threads.get(&thread);
    listed.is_some_and(|listed| spaces::is_hidden(index, listed.target))
}

pub fn all(
    board: &ClientState,
    showing: &sidebar::Showing,
    can_operate: bool,
    now: u64,
) -> BTreeMap<ThreadId, ThreadInfo> {
    let index = &*board.index;
    let mut asks_to_archive = questions::before_archiving_each(index);
    let icons = Icons::of(index);
    let can_open: BTreeSet<_> = index.state.once_for_each_key().map(|(id, _)| *id).collect();
    let threads = index
        .threads
        .iter()
        .filter(|(id, _)| !is_hidden(index, **id));
    let threads = threads.map(|(&id, listed)| {
        let summary = &listed.summary;
        let profile = index.state.profiles.get(&summary.profile);
        let device = index.device(listed.worker);
        let its = index.profile(summary.profile, now);
        let room = its.room_with(&summary.choice.model);
        let room = match room.has_reset(now) {
            true => &Room::Unknown,
            false => room,
        };
        let listed_as = profiles::listed_as(&index.state, summary.profile);
        let opens = profile.filter(|_| can_open.contains(&listed_as));
        let asks = asks_to_archive.remove(&id);
        let info = ThreadInfo {
            title: summary.title.clone(),
            project_name: project_name(index, listed.target),
            project_icon: meh_client::icon_within(index, id).to_owned(),
            project_tile: icons.tile(listed.target),
            space: space(board, id, now, can_operate),
            worker_name: compose::name(index, listed.worker),
            worker_icon: device_icon(index, listed.worker).to_owned(),
            worker_state: devices::in_a_word(device.is).to_string(),
            is_there: device.is_there(),
            is_online: device.is_online(),
            prompt: prompt(board, id, listed),
            profile: listed_as,
            profile_name: profile.map(|it| it.name.clone()),
            profile_icon: profile.map(|it| meh_client::harness::agent_icon(it.harness).to_string()),
            profile_says: profile.map(|it| usage::beside_its_name(&it.name, room, now)),
            usage_says: opens.and_then(|it| limits::thread_notice(&it.name, room, now)),
            model_name: crate::models::says(index, summary.profile, &summary.choice),
            has_expired: summary.has_expired(),
            can_stop: can_operate && listed.status.can_stop,
            menu: thread_menu::groups(index, id, asks.is_some(), can_operate),
            asks_to_archive: asks.map(|its| ArchiveQuestion {
                title: its.title,
                text: its.text,
                button: its.button.to_owned(),
            }),
            pr: Together::of(summary).map(icons::of_pull_requests),
            in_another_project: meh_client::target_elsewhere(index, id).is_some(),
            parent: summary.parent.filter(|parent| !is_hidden(index, *parent)),
            parent_title: meh_client::parent(index, id).map(|(_, title)| title.to_string()),
            top: sidebar::top_of(index, showing, id),
        };
        (id, info)
    });
    threads.collect()
}

fn space(board: &ClientState, thread: ThreadId, now: u64, can_operate: bool) -> Option<SpaceInfo> {
    let index = &*board.index;
    let (id, its) = shown_space(index, thread)?;
    let owner = index.device(its.owner_device_id);
    let start = board.space_start(thread);
    let start = start.filter(|_| !its.unavailable);
    let notice = start.as_ref();
    let notice = notice.and_then(|(_, start)| compose::space::notice(index, id, start, now));
    Some(SpaceInfo {
        device_name: index.state.device_name(its.owner_device_id),
        device_icon: device_icon(index, its.owner_device_id).to_owned(),
        device_state: devices::in_a_word(owner.is).to_string(),
        is_online: owner.is_online(),
        unavailable: spaces::why_unavailable(index, its),
        has_begun: spaces::can_archive(index, its),
        picks_its_model: can_operate && start.is_some(),
        notice,
    })
}

fn prompt(board: &ClientState, thread: ThreadId, listed: &Listed) -> String {
    match board.space_start(thread) {
        Some(_) => EMPTY_SPACE_PROMPT.to_owned(),
        None => compose::prompt(&board.index, listed),
    }
}
