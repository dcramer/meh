use super::*;
use crate::{app_state::Status, theme::AppTheme, update_ring, updates::Standing};
use meh_client::{
    active_updates::{self, Mark, Row, What},
    sidebar::Page,
};
use meh_link::{api::Index, shared::Profile};
use meh_proto::profile::Harness;
use std::time::Instant;

const RING: Pixels = px(9.);

impl Shell {
    pub(super) fn underway(&self, cx: &App) -> Vec<Row> {
        let hub = self.hub.read(cx);
        let is_current = match hub.status {
            Status::Online => true,
            Status::Offline(_) => hub.is_gateway_updating(),
            _ => false,
        };
        let app_goes_to = match hub.updates.standing {
            Standing::Getting(version) => Some(version),
            _ => None,
        };
        active_updates::rows(is_current.then_some(&hub.index), app_goes_to)
    }

    pub(super) fn render_underway(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rows = self.underway(cx).into_iter();
        let rows: Vec<_> = rows.map(|row| self.render_update(&row, cx)).collect();
        (!rows.is_empty()).then(|| {
            div()
                .id("underway")
                .role(Role::Group)
                .named("Updates")
                .flex()
                .flex_none()
                .flex_col()
                .mb(px(6.))
                .children(rows)
                .into_any_element()
        })
    }

    fn render_update(&self, row: &Row, cx: &mut Context<Self>) -> Stateful<Div> {
        let look = look(cx);
        let key = row.what.to_string();
        let hub = self.hub.read(cx);
        let trials = &hub.updates.trials;
        let (proven, leads_to) = match row.what {
            What::Device(device) => (
                trials.share(device, Instant::now()),
                At::Settings(Page::Devices),
            ),
            What::Agent(agent) => (0., page_of(&hub.index, agent)),
            What::NewAgent(agent) => {
                let its = agent.slug().parse().map(At::ExtensionSettings);
                (0., its.unwrap_or(At::Settings(Page::Extensions)))
            }
            What::Extension(_) => (0., At::Settings(Page::Extensions)),
            What::Skills(_) => (0., At::Settings(Page::Skills)),
            What::App => (0., At::Settings(Page::Devices)),
        };
        let ring = update_ring::draw(row.shows, proven, format!("bell-ring-{key}"), cx);
        div()
            .id(SharedString::from(format!("underway-{key}")))
            .role(Role::Button)
            .named(row.aloud())
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(ROW)
            .pl(px(9.))
            .pr(px(6.))
            .rounded(ui::corner::CONTROL)
            .cursor_pointer()
            .hover(|style| style.bg(look.raise_2))
            .ring(look.focus)
            .child(self.render_logo(&row.logo, cx))
            .child(name_and_version(&row.name, row.version.as_ref(), &look))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .text_size(ui::text::NOTE)
                    .text_color(look.quiet)
                    .child(row.status())
                    .child(ring),
            )
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.over = None;
                shell.go(leads_to, window, cx);
                cx.notify();
            }))
    }
}

fn page_of(index: &Index, agent: Harness) -> At {
    let mut all = index.state.once_for_each_key();
    let shows_it = |its: &Profile| its.harness == agent && its.account.provider().is_none();
    let first = all.find(|(_, its)| shows_it(its));
    first.map_or(At::Settings(Page::Profiles), |(id, _)| At::Profile(*id))
}

pub(super) fn name_and_version(name: &str, version: Option<&String>, look: &AppTheme) -> Div {
    let version = version.map(|version| {
        div()
            .flex_none()
            .text_size(ui::text::NOTE)
            .text_color(look.quiet)
            .child(version.clone())
    });
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(7.))
        .child(div().min_w_0().truncate().child(name.to_owned()))
        .children(version)
}

pub(super) fn ring(mark: Mark, look: &AppTheme) -> AnyElement {
    let icon = ui::icon(meh_client::icons::UPDATING).size(RING);
    match mark {
        Mark::Turning => ui::turning(icon, look.text),
        Mark::Waiting => icon.text_color(look.quiet).into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{
        id::{KeyId, ProfileId},
        profile::Account,
    };
    use std::prelude::v1::test;

    #[test]
    fn an_agent_opens_the_profile_that_shows_its_update() {
        let mut index = Index::default();
        let agent = Harness::Codex;
        let [others, with_a_key, own] = [1, 2, 3].map(ProfileId::made_at);
        let mut adds = |id, harness, account| {
            let its = Profile {
                name: String::new(),
                harness,
                account,
                group: None,
            };
            index.state.profiles.insert(id, its);
            page_of(&index, agent)
        };
        let subscription = || Account::Subscription {
            email: None,
            plan: None,
            organization: None,
        };
        let list = At::Settings(Page::Profiles);
        assert_eq!(adds(others, Harness::ClaudeCode, subscription()), list);
        let key = Account::Provider {
            provider: "openrouter".into(),
            key: KeyId::made_at(1),
            ends: String::new(),
        };
        assert_eq!(
            adds(with_a_key, agent, key),
            list,
            "a key's page has no agent"
        );
        assert_eq!(adds(own, agent, subscription()), At::Profile(own));
    }
}
