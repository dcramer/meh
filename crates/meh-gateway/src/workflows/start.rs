use super::{cleanup, connectors_skills, install_telemetry, permissions, sync};
use crate::{
    Components, Core, Keep, Result, View, While,
    base::{GatewayStorage, Tx},
    components::{
        agents::{self, OpenAi},
        artifacts, automations, connectors, events, exports, extensions, github, members,
        notifications, programs, projects, skills, spaces, threads, todos, updates, usage, views,
        webhooks,
    },
    now_ms,
    shared::{
        account, flags, permissions::forget_files_without_request, sidebar_order, sign_ins,
        space_clients, streams,
    },
};
use meh_daemon_common::{agent_releases::ReleaseSources, internet::Internet};
use meh_link::keys::DeviceKey;

pub struct From {
    pub internet: Internet,
    pub openai: OpenAi,
    pub newest: ReleaseSources,
    pub apps: extensions::Apps,
    pub key: DeviceKey,
}

pub fn load(
    tx: &Tx,
    usage: usage::Book,
    storage: &GatewayStorage,
    from: From,
) -> Result<Components> {
    let From {
        internet,
        openai,
        newest,
        apps,
        key,
    } = from;
    Ok(Components {
        account: account::State::default(),
        agents: agents::load(tx, openai)?,
        automations: automations::State::load(),
        connectors: connectors::load(tx, internet.clone())?,
        events: events::load(tx)?,
        exports: exports::load()?,
        extensions: extensions::load(tx, &apps, storage)?,
        github: github::load(tx)?,
        artifacts: artifacts::State::load(),
        members: members::load(tx)?,
        flags: flags::load(tx)?,
        notifications: notifications::load(tx, key)?,
        programs: programs::load(tx, newest)?,
        projects: projects::load(tx)?,
        sign_ins: sign_ins::State::load(tx, internet, apps.with_a_secret())?,
        skills: skills::load(tx, storage, connectors_skills::PROVIDER)?,
        spaces: spaces::load(tx)?,
        space_clients: space_clients::State::default(),
        streams: streams::State::default(),
        threads: threads::load(tx)?,
        updates: updates::load(tx, storage)?,
        usage,
        todos: todos::load(tx)?,
        views: views::load(tx)?,
        webhooks: webhooks::load(tx)?,
    })
}

pub fn settle(core: &mut Core) {
    let settled = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        updates::picks_a_channel(step)?;
        extensions::put_in(step)?;
        extensions::forget_what_acts_while_off(step)?;
        sign_ins::forget(step)?;
        if step
            .settings()
            .spaces
            .values()
            .any(|its| step.settings().chat_in(&its.group).is_none())
        {
            step.edit(|_| Ok(()))?;
        }
        forget_files_without_request(step.tx())?;
        notifications::settle_subthreads(step)?;
        exports::forget(step)?;
        sidebar_order::rebuild(step)
    });
    if let Err(error) = settled {
        meh_telemetry::report!(
            error,
            "couldn't pick a channel, put in what ships, and forget the sign-ins of what's gone"
        );
    }
}

pub fn show(view: &mut View) {
    let Components {
        account: _,
        agents: _,
        automations: _,
        connectors: _,
        events: _,
        exports: _,
        extensions: _,
        github: _,
        artifacts: _,
        members: _,
        flags: _,
        notifications: _,
        programs: _,
        projects: _,
        sign_ins: _,
        skills: _,
        spaces: _,
        space_clients: _,
        streams: _,
        threads: _,
        updates: _,
        usage: _,
        todos: _,
        views: _,
        webhooks: _,
    } = view.parts();
    agents::show(view);
    sync::sign_ins(view);
    connectors::show(view);
    exports::follow(view);
    extensions::show(view);
    extensions::follow(view);
    extensions::sync_cache(view);
    github::show(view);
    notifications::show(view, now_ms());
    skills::follow(view);
    cleanup::follow(view);
    super::threads::expiring::auto_expire::follow(view);
    install_telemetry::follow(view);
    programs::follow(view);
    projects::follow_icons(view);
    updates::changed(view);
    permissions::show(view);
    todos::follow(view, now_ms());
    views::show(view);
    super::views::plan_glances(view);
    if let Err(error) = automations::show(view) {
        meh_telemetry::report!(error, "couldn't load automations");
    }
    super::automations::follow(view);
    super::events::follow(view);
}
