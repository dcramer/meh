use super::{big, big_logo};
use crate::{
    groups::Grouped,
    overlays::{Answer, then},
    shell::{At, Shell},
    theme::look,
    ui::{
        self, Weight,
        rows::{Head, Row, group, needs_you, section},
    },
};
use gpui_kit::*;
use meh_client::actions::InWords as _;
use meh_client::{
    formatting,
    provider_keys::{
        self, KeysAgent, ProviderOff, how_many_on, no_agent_has_a_model, turning_agent,
        turning_provider_on,
    },
};
use meh_link::{
    api::{
        Hidden,
        profiles::{AddProfile, ProfileSource},
        settings::Change,
    },
    shared::Profile,
};
use meh_proto::{
    id::{KeyId, ProfileId},
    profile::Harness,
};

impl Shell {
    pub(super) fn key_logo(&self, profile: &Profile, cx: &App) -> Svg {
        let state = &self.hub.read(cx).index.state;
        match profile.account.provider() {
            Some(provider) => {
                let icon = provider_keys::provider_icon(state, provider);
                big(ui::icon(&icon).text_color(look(cx).text))
            }
            None => big_logo(profile.harness, cx),
        }
    }

    pub(super) fn render_key(
        &mut self,
        (id, key): (ProfileId, KeyId),
        profile: &Profile,
        more: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let state = &self.hub.read(cx).index.state;
        let who = formatting::pays_with(state, profile);
        let head = Head::new(profile.name.clone())
            .below(self.at, &cx.weak_entity(), cx)
            .lead(self.key_logo(profile, cx))
            .about(ui::quiet(who, cx))
            .action(more);
        let mut content = vec![head.render()];
        content.extend(self.why_a_key_waits(id, key, cx));
        content.extend(self.render_credit(key, cx));
        content.extend(self.render_limits_of(id, profile, cx));
        content.push(self.render_used(id, cx));
        let agents = provider_keys::agents(&self.hub.read(cx).index.state, key);
        let agents = agents.into_iter().map(|its| self.agent_row(key, its, cx));
        content.push(section("Agents that may use it", agents));
        let models = self.models_row(key, cx);
        content.push(group([models, self.group_row(Grouped::Profile(id), cx)]));
        content.push(self.render_profile_env(id, window, cx));
        content
    }

    fn why_a_key_waits(
        &self,
        id: ProfileId,
        key: KeyId,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        if let Some(off) = turning_provider_on(&index.state, key) {
            let ProviderOff { why, change, agent } = off;
            let add_back = ui::button("add-back", "Add back", Weight::Plain, cx).on_click(
                cx.listener(move |shell, _, window, cx| match agent {
                    Some(agent) => shell.ask_to_add_back(agent, vec![change.clone()], window, cx),
                    None => shell.change(change.clone(), cx),
                }),
            );
            let row = Row::new(why).lead(needs_you(cx));
            return Some(group([row.control(add_back).render(cx)]));
        }
        let row = Row::new(provider_keys::why_its_refused(index, key)?).lead(needs_you(cx));
        let action = if provider_keys::is_oauth(&index.state, key) {
            ui::button("sign-in-again", "Sign in again", Weight::Plain, cx)
                .on_click(cx.listener(move |shell, _, window, cx| shell.sign_in_to(id, window, cx)))
        } else {
            ui::button("replace-key", "Replace key", Weight::Plain, cx).on_click(
                cx.listener(move |shell, _, window, cx| shell.ask_for_another_key(id, window, cx)),
            )
        };
        Some(group([row.control(action).render(cx)]))
    }

    fn render_credit(&self, key: KeyId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let state = &hub.index.state;
        let add = provider_keys::add_credit(state, key).map(|page| {
            ui::button("add-credit", "Add credit", Weight::Plain, cx)
                .on_click(move |_, _, cx| cx.open_url(&page))
        });
        let row = Row::new(self.credit_says(key, cx)?).show_some(add);
        Some(section("Credit", [row.render(cx)]))
    }

    fn ask_to_add_back(
        &mut self,
        agent: Harness,
        changes: Vec<Change>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (asks, what) = provider_keys::asks_to_turn_on(agent);
        let turns = then(move |shell: &mut Self, _, cx| {
            for change in changes.clone() {
                shell.change(change, cx);
            }
        });
        self.confirm(asks, what, "Add back", turns, window, cx);
    }

    fn agent_row(&self, key: KeyId, its: KeysAgent, cx: &mut Context<Self>) -> Stateful<Div> {
        let about = provider_keys::about_agent(&self.hub.read(cx).index, &its);
        let (agent, on) = (its.agent, its.is_on);
        let id = SharedString::from(format!("may-use-{}", agent.slug()));
        let switch = ui::switch(id, agent.name(), on, cx).on_click(cx.listener({
            let its = its.clone();
            move |shell, _, window, cx| {
                let state = &shell.hub.read(cx).index.state;
                let changes = turning_agent(state, key, &its, !on);
                if its.is_turned_off {
                    return shell.ask_to_add_back(agent, changes, window, cx);
                }
                let asks = provider_keys::asks_to_turn_off(state, key, agent);
                for change in changes {
                    shell.change_agents(change, asks.clone(), window, cx);
                }
            }
        }));
        Row::new(agent.name())
            .lead(ui::agent(agent, &look(cx)).size(px(20.)))
            .detail(about.unwrap_or_default())
            .control(switch)
            .render(cx)
    }

    fn models_row(&self, key: KeyId, cx: &mut Context<Self>) -> Stateful<Div> {
        let hub = self.hub.read(cx);
        let on = how_many_on(&hub.index.state, key);
        let waits = no_agent_has_a_model(&hub.index, key).then(|| needs_you(cx));
        let row = Row::new("Models").state(on, cx).show_some(waits);
        let open =
            cx.listener(move |shell, _, window, cx| shell.go(At::KeyModels(key), window, cx));
        row.opens("models", open).plain().render(cx)
    }

    pub fn ask_for_another_key(
        &mut self,
        id: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &self.hub.read(cx).index.state;
        let Some(profile) = state.profiles.get(&id) else {
            return;
        };
        let Some(provider) = profile.account.provider().map(str::to_owned) else {
            return;
        };
        let title = format!("Replace the key of {}", profile.name);
        let group = profile.group.clone();
        self.ask_for_secret(
            title,
            move |_, typed, _, _| {
                let from = ProfileSource::Provider {
                    provider: provider.clone(),
                    key: Hidden(typed),
                    name: None,
                    agents: [].into(),
                };
                let group = group.clone();
                Answer::does(AddProfile { id, group, from }.said_as("replace it"))
            },
            window,
            cx,
        );
        self.names_the_dialog(
            "Your agents use it from their next turn, and your gateway deletes the old one.",
            "Replace key",
        );
    }
}
