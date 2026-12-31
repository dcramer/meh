use super::{Adding, NOWHERE, Stage, Tried};
use crate::{
    setup::{Setup, Step},
    shell::{At, Shell},
    theme::look,
    ui::{
        self, Weight,
        rows::{CORNER, Row, grid, group},
    },
};
use gpui_kit::*;
use meh_client::{
    billing_options::{self, KeyFrom},
    formatting, now_ms,
    provider_keys::{self, cant_list, turning_agent},
};
use meh_link::{
    api::{
        Index,
        extensions::view_model::{
            ExtensionPageView, ItsAgent, NextStep, StatusBadge, Tone, YourKey,
        },
        profiles::ProfileSource,
        settings::Change,
    },
    placement,
    shared::Profile,
};
use meh_proto::{
    extension::ExtensionId,
    id::{DeviceId, ProfileId},
    profile::Harness,
};
use std::sync::Arc;

const TILE: Pixels = px(52.);

#[derive(Clone, Copy)]
pub(super) struct SetsUp {
    id: ExtensionId,
    pub(super) agent: Harness,
    was_just_added: bool,
}

pub(super) fn could_sign_in_on(index: &Index, id: DeviceId, agent: Harness) -> bool {
    let device = index.state.devices.get(&id);
    device.is_some_and(|its| its.takes_threads())
        && index.device(id).is_online()
        && placement::runs_agent(index, id, agent)
}

impl Adding {
    pub fn follows_its_question(&self) -> bool {
        self.sets_up.is_some_and(|its| its.was_just_added)
    }

    pub fn leaves_with(&self) -> &'static str {
        match self.stage {
            Stage::SetUp => "Later",
            Stage::Devices => "Close",
            _ => "Cancel",
        }
    }

    pub(super) fn first_of(&self, stage: Stage) -> Stage {
        match stage {
            Stage::Kind | Stage::Keys if self.sets_up.is_some() => Stage::SetUp,
            stage => stage,
        }
    }

    pub(super) fn id_for(&mut self, from: &ProfileSource) -> ProfileId {
        let (whose, key) = match from {
            ProfileSource::Provider { provider, key, .. } => (provider.as_str(), key),
            ProfileSource::Key { harness, key, .. } => (harness.slug(), key),
            _ => return self.profile(),
        };
        if let Some(id) = self.again {
            return id;
        }
        let is_the_same = |tried: &&Tried| tried.whose == whose && tried.key == key.0;
        let tried = self.tried.as_ref().filter(is_the_same);
        let id = tried.map_or_else(|| ProfileId::made_at(now_ms()), |tried| tried.id);
        let (whose, key) = (whose.to_owned(), key.0.clone());
        self.tried = Some(Tried { whose, key, id });
        id
    }
}

impl Shell {
    fn sets_up(&self) -> Option<(SetsUp, &Adding)> {
        match &self.setup.as_ref()?.step {
            Step::Profile(adding) => Some((adding.sets_up?, adding)),
            _ => None,
        }
    }

    pub fn agent_being_set_up(&self) -> Option<ExtensionId> {
        self.sets_up().map(|(its, _)| its.id)
    }

    pub fn lists_models_for(&self) -> Option<Harness> {
        self.sets_up().map(|(its, _)| its.agent)
    }

    fn page_of_its_agent(&self) -> Option<Arc<ExtensionPageView>> {
        let id = self.agent_being_set_up()?;
        self.page_of_extension(id).here().cloned()
    }

    pub fn set_up_agent(
        &mut self,
        id: ExtensionId,
        was_just_added: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let gateway = self.link(cx).map(|link| link.paired().gateway);
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let mut agents = index.state.agents();
        let Some(agent) = agents.find(|agent| agent.slug() == id.as_str()) else {
            return;
        };
        drop(agents);
        let runs_it = |id: &DeviceId| could_sign_in_on(index, *id, agent);
        let first = index.workers.keys().copied().find(runs_it);
        let Some(worker) = gateway.filter(runs_it).or(first).or(gateway) else {
            return;
        };
        let sets_up = SetsUp {
            id,
            agent,
            was_just_added,
        };
        let adding = Adding {
            sets_up: Some(sets_up),
            stage: Stage::SetUp,
            ..Adding::new(&hub.board, worker, agent)
        };
        self.setup = Some(Setup::profile(adding, None, window, cx));
        self.leave_over(window, cx);
        self.let_go_of_page(cx);
        self.focus.focus(window, cx);
        self.follow_whats_shown(cx);
        let needs_nothing = |its: &ItsAgent| its.next == NextStep::Installs;
        let page = self.page_of_its_agent();
        let its = page.as_ref().and_then(|page| page.agent.as_ref());
        if was_just_added && its.is_some_and(needs_nothing) {
            self.waits_for_devices(cx);
        }
        cx.notify();
    }

    pub fn follow_agent_being_set_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.agent_being_set_up();
        if id.is_some_and(|id| !self.is_there(At::ExtensionSettings(id), cx)) {
            self.close_setup(window, cx);
        }
    }

    pub(super) fn asks_for_the_agent(&mut self, cx: &mut Context<Self>) {
        let Some((its, _)) = self.sets_up() else {
            return;
        };
        if !self.hub.read(cx).index.state.wants_agent(its.agent) {
            let extension = its.id.to_string();
            self.change(Change::WantAgent { extension }, cx);
        }
    }

    pub(super) fn waits_for_devices(&mut self, cx: &mut Context<Self>) {
        self.asks_for_the_agent(cx);
        self.goes_back_to(Stage::Devices, None, cx);
    }

    pub(super) fn goes_on_with_its_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((its, _)) = self.sets_up() else {
            return;
        };
        let page = self.page_of_its_agent();
        match page.and_then(|page| page.agent.as_ref().map(|its| its.next)) {
            Some(NextStep::Installs) => self.waits_for_devices(cx),
            Some(NextStep::Models { key }) => {
                let mut all = self.hub.read(cx).index.state.paid_with(key);
                let found = all.find(|(_, profile)| profile.harness == its.agent);
                let Some(id) = found.map(|(id, _)| *id) else {
                    return;
                };
                drop(all);
                self.asks_for_the_agent(cx);
                self.picks_models(id, window, cx);
            }
            Some(NextStep::Waits) | None => {}
        }
    }

    pub(super) fn may_leave_models(&self, cx: &App) -> bool {
        if self.sets_up().is_none() {
            return true;
        }
        let Some(key) = self.key_being_added(cx) else {
            return false;
        };
        let page = self.page_of_its_agent();
        let agent = page.as_ref().and_then(|page| page.agent.as_ref());
        let its = agent.and_then(|agent| agent.keys.iter().find(|its| its.key == key));
        its.is_some_and(|its| its.is_on && !its.lacks_a_model) || cant_list(&self.models_of(key))
    }

    pub fn how_far_it_is_installed(&self, cx: &App) -> Option<AnyElement> {
        let (_, adding) = self.sets_up()?;
        if matches!(adding.stage, Stage::Devices) {
            return None;
        }
        let page = self.page_of_its_agent()?;
        let says = page.agent.as_ref()?.installs.as_ref()?;
        Some(self.says_how_it_installs(says, cx))
    }

    pub fn says_how_it_installs(&self, says: &StatusBadge, cx: &App) -> AnyElement {
        let is_going = says.tone == Tone::Working;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(7.))
            .children(is_going.then(|| ui::spinner(&look(cx))))
            .child(ui::quiet(says.words.clone(), cx).font_weight(FontWeight::NORMAL))
            .into_any_element()
    }

    pub(super) fn render_set_up_agent(&self, cx: &mut Context<Self>) -> (String, Vec<AnyElement>) {
        let (Some((its, adding)), Some(page)) = (self.sets_up(), self.page_of_its_agent()) else {
            return (String::new(), vec![self.foot(None, vec![], cx)]);
        };
        let agent = page.agent.clone().unwrap_or_default();
        let keys = agent.keys.iter();
        let keys: Vec<_> = keys
            .filter_map(|key| self.your_key(its.agent, *key, cx))
            .collect();
        let on = self.agents_that_run(adding, cx);
        let state = &self.hub.read(cx).index.state;
        let from = billing_options::keys(state, &[its.agent]).into_iter();
        let from = from.filter(|from| match from {
            KeyFrom::Maker(agent, _) => on.contains_key(agent),
            KeyFrom::Provider(provider) => provider.agents.contains(&its.agent),
        });
        let from: Vec<_> = from.collect();
        let has_plans = !billing_options::plans(state, &[its.agent]).is_empty();
        let tiles = from.into_iter().map(|from| {
            let (icon, device) = match &from {
                KeyFrom::Maker(agent, _) => (ui::agent(*agent, &look(cx)), on.get(agent).copied()),
                KeyFrom::Provider(its) => (ui::icon(&its.icon).text_color(look(cx).text), None),
            };
            let name = SharedString::from(from.name().to_owned());
            let shown = div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(icon.size(px(16.)).flex_none())
                .child(div().font_weight(FontWeight::MEDIUM).child(name));
            self.key_tile(from, device, TILE, shown, cx)
        });
        let tiles: Vec<_> = tiles.collect();
        let part = |label: &'static str, what: AnyElement| {
            let part = div().flex().flex_col().flex_none().gap(px(8.));
            part.child(ui::label(label, cx)).child(what)
        };
        let mut all = vec![];
        if !keys.is_empty() {
            all.push(part("Your keys", group(keys)));
        }
        if !tiles.is_empty() {
            all.push(part("Add a key", grid(tiles, 2)));
        }
        if has_plans {
            let ways = self.ways(adding, &on, cx);
            all.push(match ways.is_empty() {
                true => ui::quiet(NOWHERE, cx).flex_none(),
                false => div().flex_none().child(group(ways)),
            });
        }
        let body = div()
            .id("ways-to-pay")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(18.))
            .overflow_y_scroll()
            .rounded(CORNER)
            .children(all);
        let may_go_on = agent.next != NextStep::Waits;
        let needs = format!("{} needs a {}", page.name, agent.pays_with);
        let needs = (!may_go_on).then(|| ui::quiet(needs, cx).into_any_element());
        let next = self.next_button("Next", may_go_on, cx);
        let content = vec![body.into_any_element(), self.foot(needs, vec![next], cx)];
        (format!("Set up {}", page.name), content)
    }

    fn your_key(
        &self,
        agent: Harness,
        its: YourKey,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let state = &self.hub.read(cx).index.state;
        let (_, profile) = state.paid_with(its.key).next()?;
        let name = state.key_name(its.key);
        let who = formatting::pays_with(state, profile);
        let icon = self.icon_of_key(profile, cx);
        let YourKey { key, is_on, .. } = its;
        let id = SharedString::from(format!("may-use-{key}"));
        let switch = ui::switch(id, name.clone(), is_on, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                let state = &shell.hub.read(cx).index.state;
                let mut all = provider_keys::agents(state, key).into_iter();
                let Some(its) = all.find(|its| its.agent == agent) else {
                    return;
                };
                let asks = provider_keys::asks_to_turn_off(state, key, agent);
                for change in turning_agent(state, key, &its, !is_on) {
                    shell.change_agents(change, asks.clone(), window, cx);
                }
            },
        ));
        let row = Row::new(name).lead(icon).detail(who).control(switch);
        Some(row.render(cx))
    }

    fn icon_of_key(&self, profile: &Profile, cx: &App) -> Svg {
        let state = &self.hub.read(cx).index.state;
        let provider = profile.account.provider().unwrap_or_default();
        let icon = provider_keys::provider_icon(state, provider);
        ui::icon(&icon).size(px(16.)).text_color(look(cx).text)
    }

    pub fn submit_installing_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let is_devices = matches!(
            self.setup.as_ref().map(|setup| &setup.step),
            Some(Step::Profile(adding)) if matches!(adding.stage, Stage::Devices)
        );
        if !is_devices {
            return false;
        }
        let id = self
            .page_of_its_agent()
            .and_then(|page| page.agent.as_ref()?.starts_with);
        if let Some(id) = id {
            self.close_setup(window, cx);
            self.new_thread_with(id, window, cx);
            return true;
        }
        false
    }

    pub(super) fn render_where_it_installs(
        &self,
        cx: &mut Context<Self>,
    ) -> (String, Vec<AnyElement>) {
        let Some(page) = self.page_of_its_agent() else {
            return (String::new(), vec![self.foot(None, vec![], cx)]);
        };
        let agent = page.agent.clone().unwrap_or_default();
        let tone = agent.installs.as_ref().map(|its| its.tone);
        let title = match tone {
            Some(Tone::Done) => format!("{} is ready", page.name),
            Some(Tone::Working) => format!("Installing {}", page.name),
            _ => page.name.clone(),
        };
        let its = page.runs_on.as_ref();
        let rows = its.map_or_else(Vec::new, |its| self.rows_that_run_it(its, cx));
        let rows = div()
            .id("devices")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .children(rows);
        let goes_on = tone == Some(Tone::Working);
        let goes_on = goes_on.then(|| {
            ui::quiet("You can close this. It goes on by itself.", cx)
                .flex_none()
                .into_any_element()
        });
        let starts = agent.starts_with.map(|id| {
            ui::button("new-thread", "New thread", Weight::Main, cx)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.close_setup(window, cx);
                    shell.new_thread_with(id, window, cx);
                }))
                .into_any_element()
        });
        let content = [rows.into_any_element()].into_iter().chain(goes_on);
        let foot = self.foot(None, starts.into_iter().collect(), cx);
        (title, content.chain([foot]).collect())
    }
}
