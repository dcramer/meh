use super::{big, big_logo};
use crate::{
    groups::Grouped,
    look::look,
    names::Named as _,
    over::{Answer, Wait, then},
    rows::{Head, Row, group, needs_you, section},
    shell::{At, Shell},
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_client::{
    known::Is,
    provider_keys::{self, KeysAgent, how_many_on, turning_agent, turning_provider_on},
    sign_ins, words,
};
use meh_link::{
    api::{
        Hidden,
        profiles::{AddProfile, ProfileSource},
    },
    shared::Profile,
};
use meh_proto::id::{KeyId, ProfileId};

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

    pub(super) fn agents_of_key(&self, key: KeyId, cx: &App) -> Div {
        let state = &self.hub.read(cx).index.state;
        let on = provider_keys::agents_on(state, key).into_iter();
        let logos = on.map(|agent| {
            div()
                .id(agent.slug())
                .role(Role::Image)
                .named(agent.name())
                .tooltip(ui::tip(agent.name(), &self.holes))
                .child(ui::agent(agent, &look(cx)))
        });
        let row = div().flex().flex_none().items_center().gap(px(8.));
        row.children(logos)
    }

    pub(super) fn credit_of(&self, key: KeyId, cx: &App) -> Option<String> {
        let left = self.hub.read(cx).board.credit_of_key(key).answer?;
        Some(provider_keys::credit((*left)?))
    }

    pub(super) fn render_key(
        &self,
        (id, key): (ProfileId, KeyId),
        profile: &Profile,
        more: AnyElement,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let state = &self.hub.read(cx).index.state;
        let who = words::pays_with(state, profile);
        let head = Head::new(profile.name.clone())
            .below(self.at, &cx.weak_entity(), cx)
            .lead(self.key_logo(profile, cx))
            .about(ui::quiet(who, cx).text_size(ui::CONTROL))
            .action(more);
        let mut content = vec![head.render()];
        content.extend(self.why_a_key_waits(id, key, cx));
        content.extend(self.render_credit(key, profile, cx));
        content.push(self.render_used(id, cx));
        let agents = provider_keys::agents(&self.hub.read(cx).index.state, key);
        let agents = agents.into_iter().map(|its| self.agent_row(key, its, cx));
        let agents: Vec<_> = agents.collect();
        content.push(section("Agents that may use it", agents));
        let models = self.models_row(key, cx);
        content.push(group([models, self.group_row(Grouped::Profile(id), cx)]));
        content
    }

    fn why_a_key_waits(
        &self,
        id: ProfileId,
        key: KeyId,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        if let Some((why, change)) = turning_provider_on(&index.state, key) {
            let turn_on = ui::button("turn-on", "Turn on", Weight::Plain, cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.change(change.clone(), cx)));
            let row = Row::new(why).lead(needs_you(cx));
            return Some(group([row.control(turn_on).render(cx)]));
        }
        let mut same = index.state.paid_with(key);
        let to = same.find_map(|(id, _)| sign_ins::of_profile(index, *id).pop())?;
        let row = Row::new(sign_ins::not_signed_in(index, to)).lead(needs_you(cx));
        let replace = ui::button("replace-key", "Replace key", Weight::Plain, cx).on_click(
            cx.listener(move |shell, _, window, cx| shell.ask_for_another_key(id, window, cx)),
        );
        Some(group([row.control(replace).render(cx)]))
    }

    fn render_credit(
        &self,
        key: KeyId,
        profile: &Profile,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let state = &hub.index.state;
        if !provider_keys::tells_credit(state, key) {
            return None;
        }
        let add = provider_keys::add_credit(state, key).map(|page| {
            ui::button("add-credit", "Add credit", Weight::Plain, cx)
                .on_click(move |_, _, cx| cx.open_url(&page))
        });
        let seen = hub.board.credit_of_key(key);
        let provider = state.extension_name(profile.account.provider().unwrap_or_default());
        let row = match (self.credit_of(key, cx), &seen.is) {
            (Some(left), _) => Row::new(left),
            (None, Is::Coming) => Row::new("Asking"),
            (None, Is::Current) => Row::new(format!("{provider} doesn't tell meh what's left")),
            (None, is) => {
                let why = hub.why_not(is);
                Row::new(why.unwrap_or_else(|| format!("Couldn't ask {provider}")))
            }
        };
        let row = match add {
            Some(add) => row.control(add),
            None => row,
        };
        Some(section("Credit", [row.render(cx)]))
    }

    fn agent_row(&self, key: KeyId, its: KeysAgent, cx: &mut Context<Self>) -> Stateful<Div> {
        let (agent, on) = (its.agent, its.is_on);
        let id = SharedString::from(format!("may-use-{}", agent.slug()));
        let switch = ui::switch(id, agent.name(), on, cx).on_click(cx.listener({
            let its = its.clone();
            move |shell, _, window, cx| {
                let state = &shell.hub.read(cx).index.state;
                let changes = turning_agent(state, key, &its, !on);
                let asks = format!("Turn off {} for {}?", agent.name(), state.key_name(key));
                for change in changes {
                    shell.change_agents(change, asks.clone(), window, cx);
                }
            }
        }));
        Row::new(agent.name())
            .lead(ui::agent(agent, &look(cx)).size(px(20.)))
            .detail(its.only.unwrap_or_default())
            .control(switch)
            .render(cx)
    }

    fn models_row(&self, key: KeyId, cx: &mut Context<Self>) -> Stateful<Div> {
        let hub = self.hub.read(cx);
        let listed = hub.board.models_of_key(key).answer;
        let on = how_many_on(&hub.index.state, key, listed.as_deref());
        let row = Row::new("Models").state(format!("{on} on"), cx);
        let row = match on {
            0 => row.show(needs_you(cx)),
            _ => row,
        };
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
            move |shell, typed, _, cx| {
                let Some(link) = shell.link(cx) else {
                    return Answer::Done;
                };
                let from = ProfileSource::Provider {
                    provider: provider.clone(),
                    key: Hidden(typed),
                    name: None,
                    agents: [].into(),
                };
                let group = group.clone();
                let asked = link.ask(AddProfile { id, group, from });
                Answer::Waits(Wait {
                    on: Box::pin(async move { asked.await.map(drop) }),
                    to: "replace it".into(),
                    then: then(|_, _, _| {}),
                })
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
