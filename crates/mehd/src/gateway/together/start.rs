use crate::gateway::{
    Components, Result, View,
    base::Tx,
    components::{
        agents::{self, OpenAi},
        connectors::{self, icons::Web},
        extensions, github, members, projects, skills, threads, usage,
    },
};
use std::path::Path;

pub fn load(
    tx: &Tx,
    usage: usage::Book,
    home: &Path,
    icons: Web,
    openai: OpenAi,
) -> Result<Components> {
    Ok(Components {
        agents: agents::load(tx, openai)?,
        connectors: connectors::load(tx, icons)?,
        extensions: extensions::load(tx)?,
        github: github::load(tx)?,
        members: members::load(tx)?,
        projects: projects::load(tx)?,
        skills: skills::load(tx, home)?,
        threads: threads::load(tx)?,
        usage,
    })
}

pub fn show(view: &mut View) {
    let Components {
        agents: _,
        connectors: _,
        extensions: _,
        github: _,
        members: _,
        projects: _,
        skills: _,
        threads: _,
        usage: _,
    } = view.parts();
    agents::show(view);
    connectors::show(view);
    extensions::follow(view);
    github::show(view);
    projects::follow(view);
    skills::show(view);
}
