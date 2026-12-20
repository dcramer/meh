use crate::{
    gateway::{
        Components, Result, View,
        base::Tx,
        components::{
            agents::{self, OpenAi},
            connectors::{self, icons::Web},
            exports, extensions, github, members, notifications, projects, skills, threads,
            updates, usage,
        },
    },
    install::Sources,
    now_ms,
};
use std::path::Path;

pub fn load(
    tx: &Tx,
    usage: usage::Book,
    home: &Path,
    icons: Web,
    openai: OpenAi,
    newest: Sources,
) -> Result<Components> {
    Ok(Components {
        agents: agents::load(tx, openai)?,
        connectors: connectors::load(tx, icons)?,
        exports: exports::load()?,
        extensions: extensions::load(tx)?,
        github: github::load(tx)?,
        members: members::load(tx)?,
        notifications: notifications::load(tx)?,
        projects: projects::load(tx)?,
        skills: skills::load(tx, home)?,
        threads: threads::load(tx)?,
        updates: updates::load(tx, home, newest)?,
        usage,
    })
}

pub fn show(view: &mut View) {
    let Components {
        agents: _,
        connectors: _,
        exports: _,
        extensions: _,
        github: _,
        members: _,
        notifications: _,
        projects: _,
        skills: _,
        threads: _,
        updates: _,
        usage: _,
    } = view.parts();
    agents::show(view);
    connectors::show(view);
    exports::follow(view);
    extensions::follow(view);
    github::show(view);
    notifications::show(view, now_ms());
    skills::show(view);
    updates::follow(view);
    updates::changed(view);
}
