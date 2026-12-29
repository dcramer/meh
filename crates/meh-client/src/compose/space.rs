use super::{Candidate, Picked, Start, about_its_agent, name};
use crate::{formatting, limits};
use meh_link::{
    api::{
        Index, SpaceSummary,
        agents::{self, Offered},
    },
    habitat::{self, HabitatKind},
    placement, recent_defaults,
    shared::{Where, shares},
};
use meh_proto::{
    event::ModelChoice,
    id::{ProfileId, SpaceId},
};

fn suits(index: &Index, its: &SpaceSummary, profile: ProfileId) -> bool {
    let state = &index.state;
    let Some(shared) = state.profiles.get(&profile) else {
        return false;
    };
    let is_in_its_group = shared.group.is_none() || shares(&its.group, &shared.group);
    is_in_its_group && placement::why_off(index, Some(its.owner_device_id), profile).is_none()
}

fn is_signed_in(index: &Index, its: &SpaceSummary, profile: ProfileId) -> bool {
    habitat::is_signed_in_on(index, HabitatKind::Worktree, its.owner_device_id, profile)
}

fn usual_choice(index: &Index, its: &SpaceSummary, profile: ProfileId) -> ModelChoice {
    let device = its.owner_device_id;
    let offered = agents::offered_on(index, device, profile);
    let is_there = |model: &str| offered.iter().any(|it| it.model.id == model);
    let last = recent_defaults::choice_of_profile(index, profile);
    let last = last.filter(|last| offered.is_empty() || is_there(&last.model));
    let any = ModelChoice {
        model: agents::EVERY_DEVICE_TAKES.to_owned(),
        effort: None,
    };
    agents::resolved(index, device, profile, last.unwrap_or(any))
}

fn usual_profile(index: &Index, its: &SpaceSummary) -> Option<ProfileId> {
    let suits = |id: &ProfileId| suits(index, its, *id);
    let all = index.state.profiles_on().map(|(id, _)| *id);
    let all: Vec<_> = all.filter(suits).collect();
    let is_ready = |id: &ProfileId| {
        is_signed_in(index, its, *id) && placement::needs_a_model(index, *id).is_none()
    };
    let last = recent_defaults::each(index, |listed| listed.summary.profile);
    let last: Vec<_> = last.into_iter().filter(suits).collect();
    let mut by_use = last.iter().chain(&all);
    let ready = by_use.find(|id| is_ready(id)).copied();
    ready.or(last.first().copied()).or(all.first().copied())
}

pub fn usual(index: &Index, space: SpaceId) -> Start {
    let Some(its) = index.spaces.get(&space) else {
        return Start::default();
    };
    Start {
        on: Some(Where::Computer {
            id: its.owner_device_id,
        }),
        profile: usual_profile(index, its),
        ..Start::default()
    }
}

pub fn started(index: &Index, space: SpaceId, picked: Option<&Start>) -> Start {
    let usual = usual(index, space);
    let is_still_there = |id: &ProfileId| {
        let its = index.spaces.get(&space);
        its.is_some_and(|its| suits(index, its, *id))
    };
    let Some(picked) = picked.filter(|it| it.picked.profile) else {
        return usual;
    };
    match picked.profile.filter(is_still_there) {
        Some(profile) => Start {
            profile: Some(profile),
            model: picked.model.clone(),
            picked: Picked {
                profile: true,
                ..Picked::default()
            },
            ..usual
        },
        None => usual,
    }
}

pub fn choice(index: &Index, space: SpaceId, start: &Start) -> Option<ModelChoice> {
    let its = index.spaces.get(&space)?;
    let profile = start.profile?;
    let picked = start.model.clone();
    Some(picked.unwrap_or_else(|| usual_choice(index, its, profile)))
}

pub fn offered(index: &Index, space: SpaceId, start: &Start) -> Vec<Offered> {
    let its = index.spaces.get(&space).zip(start.profile);
    its.map_or_else(Vec::new, |(its, profile)| {
        agents::offered_on(index, its.owner_device_id, profile)
    })
}

pub fn candidates(index: &Index, space: SpaceId, now: u64) -> (Vec<Candidate>, usize) {
    let state = &index.state;
    let Some(its) = index.spaces.get(&space) else {
        return (vec![], 0);
    };
    let all = state.profiles_on().count();
    let suitable: Vec<_> = state
        .profiles_on()
        .filter(|(id, _)| suits(index, its, **id))
        .collect();
    let hidden = all - suitable.len();
    let with_a_model = suitable
        .into_iter()
        .filter(|(id, _)| placement::needs_a_model(index, **id).is_none());
    let mut candidates: Vec<_> = with_a_model
        .map(|(id, profile)| Candidate {
            profile: *id,
            name: profile.name.clone(),
            harness: profile.harness,
            account: formatting::pays_with(state, profile),
            room: index.profile(*id, now).room.clone(),
            signed_in: is_signed_in(index, its, *id),
        })
        .collect();
    super::by_room(&mut candidates);
    (candidates, hidden)
}

pub fn notice(index: &Index, space: SpaceId, start: &Start, now: u64) -> Option<String> {
    let its = index.spaces.get(&space)?;
    let device = its.owner_device_id;
    let Some(profile) = start.profile else {
        let on = name(index, device);
        return Some(format!("None of your profiles can run on {on}."));
    };
    let model = choice(index, space, start)?.model;
    let refused = placement::can_start_space(index, space, profile, &model).err();
    let gets_its_key = placement::gets_its_key(index, device, profile);
    let waits = refused.as_ref().is_some_and(|why| why.may_be_later());
    if waits {
        let on = name(index, device);
        return Some(format!(
            "{on} is offline. Your message goes out once it's back."
        ));
    }
    let about = about_its_agent(index, device, profile, refused.is_some(), gets_its_key);
    let is_out = || {
        let its = index.profile(profile, now);
        let (others, _) = candidates(index, space, now);
        let has_room = |it: &Candidate| it.profile != profile && it.signed_in && !it.room.is_out();
        let named = &index.state.profiles.get(&profile)?.name;
        limits::notice(
            named,
            its.room_with(&model),
            others.iter().any(has_room),
            now,
        )
    };
    let refused = refused.map(|why| format!("{why}."));
    about.or(refused).or_else(is_out)
}
