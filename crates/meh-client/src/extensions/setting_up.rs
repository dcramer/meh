use super::name_of;
use crate::compose::{Start, usual_chats};
use meh_link::{
    api::{
        Index, StartThread,
        extensions::{ExtensionOn, SetsUp, set_up_by},
    },
    place,
    shared::Where,
};
use meh_proto::{
    content::Block,
    extension::ExtensionId,
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Begins {
    Starts(Box<StartThread>),
    SignsIn(ProfileId),
    NoProfile,
    Cant(String),
}

fn asked(name: &str, is: &ExtensionOn, what: &str, how: &str) -> String {
    let why = match is.is_ready() {
        true => format!("It works, but this could be better: {what}."),
        false => format!("It needs {what}."),
    };
    format!(
        "Set up {name} for meh on this device. {why}\n\n{how}\n\n\
         Ask me before you install or change anything, and about each licence. If something needs \
         a password, give me the command to run. meh checks again by itself after each of your \
         turns."
    )
}

fn cant_yet(
    index: &Index,
    project: ProjectId,
    profile: ProfileId,
    model: &str,
    on: &Where,
) -> Begins {
    let model = Some(model);
    match place::pick_or_wait_for_a_sign_in(index, project, profile, model, on) {
        Ok(_) => Begins::SignsIn(profile),
        Err(why) => Begins::Cant(why.words),
    }
}

pub fn sets_up(index: &Index, id: ExtensionId, device: DeviceId, now_ms: u64) -> Begins {
    let state = index.extension(id.as_str());
    let is = state.is_on(device);
    let Some((what, fix)) = is.could_be_fixed() else {
        return Begins::Cant("Nothing is missing there any more".to_owned());
    };
    let Some(how) = &fix.setup else {
        return Begins::Cant("An agent can't do this".to_owned());
    };
    if set_up_by(index, id.as_str()).contains_key(&device) {
        return Begins::Cant("Another thread sets that up already".to_owned());
    }
    let on = Where::Computer { id: device };
    let Some(usual) = usual_chats(index, None) else {
        return Begins::NoProfile;
    };
    let start_in = |project: ProjectId, profile: Option<ProfileId>| {
        let mut start = Start::usual(index, project, Some(&on));
        start.pick_place(on.clone());
        if let Some(profile) = profile {
            start.pick_profile(profile);
        }
        Some((start.profile?, start.choice(index, project)?))
    };
    let projects = || std::iter::once(usual).chain(index.state.chats());
    let others = projects().flat_map(|project| {
        let all = place::allowed(&index.state, project).into_iter();
        let suits = move |id: &ProfileId| place::suits(&index.state, project, *id);
        all.filter(suits).map(move |id| (project, Some(id)))
    });
    let all = projects().map(|project| (project, None)).chain(others);
    let ready = all.filter_map(|(project, its)| Some((project, start_in(project, its)?)));
    let mut ready = ready.filter(|(project, (profile, choice))| {
        place::pick(index, *project, *profile, Some(&choice.model), &on).is_ok()
    });
    let Some((project, (profile, choice))) = ready.next() else {
        return match start_in(usual, None) {
            Some((profile, choice)) => cant_yet(index, usual, profile, &choice.model, &on),
            None => Begins::NoProfile,
        };
    };
    let name = name_of(&index.state, id);
    let sets_up = SetsUp {
        extension: id.to_string(),
        installation: index.state.installation(id.as_str()),
        device,
    };
    Begins::Starts(Box::new(StartThread {
        id: ThreadId::made_at(now_ms),
        on,
        project,
        profile,
        choice,
        content: vec![Block::text(asked(&name, is, what, how))],
        parent: None,
        sender: None,
        title: Some(format!("Set up {name}")),
        notes: sets_up.notes(),
        message: None,
        may_wait: false,
        habitat: None,
    }))
}
