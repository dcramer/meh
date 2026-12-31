mod agent;
mod env;
mod key;
mod models;

pub use env::ProfileEnv;
pub use models::{SEARCH, Unfolded};

use crate::{
    groups::Grouped,
    overlays::{Line, then},
    settings::meters::meters,
    shell::{At, Shell},
    theme::{button_ground, look},
    ui::{
        self, Compact as _, Weight,
        rows::{Head, Row, group, needs_you, panel, section},
        table::{Table, TableRow, small, title},
    },
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    agents::turning_on,
    compose, formatting, harness, limits,
    provider_keys::{self, no_agent_has_a_model, why_its_refused},
    sidebar::Page,
    sign_ins,
    usage::DAYS_SHOWN,
};
use meh_link::{
    api::{
        profiles::RemoveProfile,
        settings::{Change, Named},
        sign_ins::SignInTo,
    },
    placement,
    shared::Profile,
};
use meh_proto::{
    extension::ExtensionId,
    id::ProfileId,
    profile::{Account, Harness},
    thread::ThreadTarget,
};
use std::iter;

fn big(logo: Svg) -> Svg {
    logo.size(px(28.))
}

fn big_logo(harness: Harness, cx: &App) -> Svg {
    big(ui::agent(harness, &look(cx)))
}

#[derive(Clone, Copy)]
struct Columns {
    left: Pixels,
    used: Pixels,
    table: Table,
}

impl Columns {
    fn for_width(width: f32) -> Self {
        let table = Table::for_width(width).two_lines();
        Self {
            left: px(136.),
            used: px(110.),
            table,
        }
    }

    fn titles(self, cx: &App) -> Div {
        let used = self
            .table
            .is_wide
            .then(|| title(format!("Tokens · {DAYS_SHOWN} days"), self.used, cx).text_right());
        let left = title("Remaining", self.left, cx).text_right();
        self.table
            .titles(Some(small("Profile", cx)), iter::once(left).chain(used))
    }
}

impl Shell {
    pub fn render_profiles(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let can_manage = self.hub.read(cx).may(meh_link::api::Scope::Manage);
        let add = can_manage.then(|| {
            ui::button("add-profile", "Add profile", Weight::Main, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.add_profile(window, cx)))
        });
        let profiles = provider_keys::listed(&self.hub.read(cx).index.state).into_iter();
        let mut profiles: Vec<_> = profiles.map(|(id, its)| (id, its.clone())).collect();
        let search = self.search_page(Page::Profiles, profiles.len(), window, cx);
        profiles.retain(|(_, profile)| {
            let account = formatting::pays_with(&self.hub.read(cx).index.state, profile);
            search.finds(&profile.name, &[Some(&account), profile.group.as_deref()])
        });
        let columns = Columns::for_width(self.room_on_a_page(window));
        let rows: Vec<_> = profiles
            .into_iter()
            .map(|(id, profile)| self.profile_row(id, profile, columns, cx))
            .collect();
        let mut head = Head::new("Profiles");
        if let Some(add) = add {
            head = head.action(add);
        }
        let mut content = vec![head.render()];
        let is_searched = search.is_on();
        content.extend(search.field);
        content.push(if rows.is_empty() && is_searched {
            ui::nothing_found(cx)
        } else if rows.is_empty() {
            let words = "A profile is a plan or a key, and the agents that use it.";
            ui::quiet(words, cx)
                .line_height(relative(1.5))
                .into_any_element()
        } else {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(columns.titles(cx))
                .child(group(rows))
                .into_any_element()
        });
        content
    }

    fn profile_row(
        &self,
        id: ProfileId,
        profile: Profile,
        columns: Columns,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let left = match placement::why_off(&self.hub.read(cx).index, None, id) {
            Some(why) => limits::Summary::plain(why),
            None => self.limit_summary(id, &profile, cx),
        };
        let level = if left.is_low { look.text } else { look.quiet };
        let wide = columns.table.is_wide;
        let act = self.required_action(id, &profile, !wide, cx);
        let stacked = !wide && act.is_some();
        let has_summary = !left.words.is_empty();
        let left = div()
            .id(SharedString::from(format!("left-{id}")))
            .flex_none()
            .w(columns.left)
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_right()
            .text_size(ui::text::CONTROL)
            .font_features(ui::even_digits())
            .text_color(level)
            .when(stacked, |cell| {
                cell.text_size(ui::text::NOTE).line_height(px(16.))
            })
            .when(has_summary, |cell| {
                let label = left.in_full();
                cell.role(if left.percent.is_some() {
                    Role::Meter
                } else {
                    Role::Label
                })
                .aria_label(label.clone())
                .tooltip(ui::tip(label, &self.holes))
            })
            .when(left.age.is_some(), |cell| cell.opacity(ui::OLD))
            .child(div().truncate().child(left.remaining().to_owned()))
            .children(left.percent.filter(|_| !stacked).map(|percent| {
                crate::chart_marks::meter_static((percent / 100.) as f32, level, 1)
            }));
        let cells = match act {
            Some(act) if !wide => vec![
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(4.))
                    .children(has_summary.then_some(left))
                    .child(act)
                    .into_any_element(),
            ],
            Some(act) => vec![
                left.into_any_element(),
                act.min_w(columns.used).justify_end().into_any_element(),
            ],
            None if wide => {
                let tokens = self
                    .used(id, cx)
                    .filter(|used| used.tokens > 0)
                    .map(|used| formatting::tokens(used.tokens));
                let used = ui::quiet(tokens.unwrap_or_else(|| "—".into()), cx)
                    .font_features(ui::even_digits())
                    .flex_none()
                    .w(columns.used)
                    .text_right();
                vec![left.into_any_element(), used.into_any_element()]
            }
            None => vec![left.into_any_element()],
        };
        let state = &self.hub.read(cx).index.state;
        let plan = div()
            .id(SharedString::from(format!("plan-{id}")))
            .min_w_0()
            .truncate()
            .tooltip(ui::tip(formatting::pays_with(state, &profile), &self.holes))
            .child(small(formatting::plan_or_key(state, &profile), cx).truncate());
        let group = profile.group.clone().map(|group| {
            ui::tag(group.clone(), true, cx)
                .id(SharedString::from(format!("group-{id}")))
                .max_w(relative(0.5))
                .tooltip(ui::tip(group, &self.holes))
        });
        let mark = match profile.account.provider_key() {
            Some(_) => None,
            None => self.agent_mark(id, profile.harness, cx),
        };
        let beside = iter::once(plan.into_any_element())
            .chain(group.map(IntoElement::into_any_element))
            .chain(mark.map(IntoElement::into_any_element));
        let row = TableRow {
            id: SharedString::from(id.to_string()),
            name: profile.name.clone(),
            icon: self.key_logo(&profile, cx).size(px(18.)),
            beside: beside.collect(),
            cells,
            chevron: Some("chevron-right"),
            is_nested: false,
            is_faint: false,
        };
        columns
            .table
            .row(row, &self.holes, cx)
            .role(Role::Link)
            .on_click(
                cx.listener(move |shell, _, window, cx| shell.go(At::Profile(id), window, cx)),
            )
    }

    fn required_action(
        &self,
        id: ProfileId,
        profile: &Profile,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let index = &self.hub.read(cx).index;
        let waits = index.profile(id, meh_client::now_ms()).needs_sign_in;
        let wanted = sign_ins::of_profile(index, id).first().copied();
        let key = profile.account.provider_key();
        let is_refused = key.is_some_and(|key| why_its_refused(index, key).is_some());
        let signs_in = waits || wanted.is_some() || is_refused;
        let to_models = key.filter(|key| !signs_in && no_agent_has_a_model(index, *key));
        if !signs_in && to_models.is_none() {
            return None;
        }
        let words = match to_models {
            Some(_) => "Choose models",
            None => sign_ins::button(&profile.account),
        };
        let button = ui::button(
            SharedString::from(format!("sign-in-{id}")),
            words,
            Weight::Plain,
            cx,
        )
        .when(compact, |button| button.compact())
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            match (to_models, wanted) {
                (Some(key), _) => shell.go(At::KeyModels(key), window, cx),
                (None, Some(to)) => shell.sign_in_wanted(to, window, cx),
                (None, None) => shell.sign_in_to(id, window, cx),
            }
        }));
        let keep = |_: &MouseDownEvent, _: &mut Window, cx: &mut App| cx.stop_propagation();
        let control = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .on_mouse_down(MouseButton::Left, keep)
            .child(needs_you(cx))
            .child(button);
        Some(control)
    }

    fn limit_summary(&self, id: ProfileId, profile: &Profile, cx: &App) -> limits::Summary {
        let now = meh_client::now_ms();
        let key = profile.account.provider_key();
        let credit = key.and_then(|key| self.credit_of(key));
        limits::summary(&self.hub.read(cx).index.profile(id, now), credit, now)
    }

    pub fn render_profile(
        &mut self,
        id: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let index = &self.hub.read(cx).index;
        let Some(profile) = index.state.profiles.get(&id).cloned() else {
            return vec![];
        };
        let more = ui::more("profile", &self.spots, &self.holes, cx)
            .bg(button_ground(&look(cx)))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("profile");
                shell.show_profile_menu(id, at, window, cx)
            }));
        if let Some(key) = profile.account.provider_key() {
            return self.render_key((id, key), &profile, more.into_any_element(), window, cx);
        }
        let waits = index.profile(id, meh_client::now_ms()).needs_sign_in;
        let mut wanted = sign_ins::of_profile(index, id);
        if waits && wanted.is_empty() {
            wanted.push(SignInTo::Profile {
                profile: id,
                on: None,
            });
        }
        let sign_ins = wanted.into_iter().enumerate().map(|(at, to)| {
            let button = ui::button(("sign-in", at), "Sign in", Weight::Plain, cx).on_click(
                cx.listener(move |shell, _, window, cx| shell.sign_in_wanted(to, window, cx)),
            );
            let row = Row::new(sign_ins::not_signed_in(index, to)).lead(needs_you(cx));
            row.control(button).render(cx)
        });
        let sign_ins: Vec<_> = sign_ins.collect();
        let sign_in = (!sign_ins.is_empty()).then(|| group(sign_ins));
        let who = formatting::pays_with(&self.hub.read(cx).index.state, &profile);
        let head = Head::new(profile.name.clone())
            .below(self.at, &cx.weak_entity(), cx)
            .lead(big_logo(profile.harness, cx))
            .about(ui::quiet(who, cx));
        let mut content = vec![head.action(more).render()];
        content.extend(self.why_its_off(id, cx));
        content.extend(sign_in);
        content.extend(self.render_limits_of(id, &profile, cx));
        content.push(self.render_used(id, cx));
        content.push(group([self.group_row(Grouped::Profile(id), cx)]));
        content.push(self.render_profile_env(id, window, cx));
        content.extend(self.render_agent(profile.harness, cx));
        content
    }

    fn why_its_off(&self, id: ProfileId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        let undo = turning_on(index, id)?;
        let why = placement::why_off(index, None, id)?;
        let turn_on = ui::button("turn-on", undo.words, Weight::Plain, cx)
            .on_click(cx.listener(move |shell, _, _, cx| shell.change(undo.change.clone(), cx)));
        let row = Row::new(why).lead(needs_you(cx));
        Some(group([row.control(turn_on).render(cx)]))
    }

    pub(super) fn profiles_of(
        &self,
        id: ExtensionId,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        let now = meh_client::now_ms();
        let its = provider_keys::with_extension(&index.state, id.as_str());
        let rows = its.into_iter().map(|(id, its)| {
            let seen = index.profile(id, now);
            let key = its.account.provider_key();
            let says = match placement::why_off(index, None, id) {
                Some(why) => why,
                None => match key {
                    Some(key) if why_its_refused(index, key).is_some() => {
                        match provider_keys::is_oauth(&index.state, key) {
                            true => "Sign in again".to_owned(),
                            false => "Needs another key".to_owned(),
                        }
                    }
                    None if seen.needs_sign_in => "Not signed in".to_owned(),
                    _ => self.limit_summary(id, its, cx).in_full(),
                },
            };
            Row::new(its.name.clone())
                .lead(self.key_logo(its, cx))
                .detail(formatting::pays_with(&index.state, its))
                .show_some(its.group.clone().map(|group| ui::tag(group, true, cx)))
                .state(says, cx)
                .opens(
                    SharedString::from(format!("profile-{id}")),
                    cx.listener(move |shell, _, window, cx| {
                        shell.go(At::Profile(id), window, cx);
                    }),
                )
                .render(cx)
        });
        let rows: Vec<_> = rows.collect();
        (!rows.is_empty()).then(|| section("Profiles", rows))
    }

    fn render_limits_of(
        &self,
        id: ProfileId,
        profile: &Profile,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        let limits = limits::limits(index, id, &[], meh_client::now_ms());
        let windows = limits.windows;
        let row = if !windows.is_empty() {
            let row = panel(cx).p(px(16.));
            row.child(meters(id, windows, cx)).id("limits")
        } else {
            let row = panel(cx).min_h(px(52.)).justify_between().id("limits");
            if index.state.pays_per_use(profile) {
                return None;
            }
            if let Some(elsewhere) = harness::limits_seen_elsewhere(&profile.account) {
                let on = elsewhere.on;
                let see = ui::button("elsewhere", format!("See in {on}"), Weight::Plain, cx)
                    .on_click(|_, _, cx| cx.open_url(elsewhere.page));
                let words = format!("{on} doesn't tell meh what's left.");
                row.child(ui::quiet(words, cx)).child(see)
            } else if profile.account.provider().is_some() {
                row.child(ui::quiet(limits.about, cx))
            } else {
                row.child(ui::quiet("Shown after its first reply.", cx))
            }
        };
        Some(section("Limits", [row]))
    }

    pub fn new_thread_with(&mut self, id: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        let state = &self.hub.read(cx).index.state;
        let suits = |target: &ThreadTarget| placement::suits(state, *target, id);
        let suiting: Vec<_> = compose::targets(state).filter(suits).collect();
        let last = self.hub.read(cx).prefs.last_project;
        let last = last.map(|its| state.resolve_target(its));
        let target = compose::likely_target(suiting.iter().copied(), last);
        match (suiting.is_empty(), state.profiles.get(&id)) {
            (false, _) => {
                self.go(At::New(target), window, cx);
                self.start_with(|start| start.pick_profile(id), window, cx);
            }
            (
                true,
                Some(Profile {
                    group: Some(group), ..
                }),
            ) if !state.projects.is_empty() => {
                let words = format!("No project is in {group} yet. Set that on a project's page.");
                self.cant(words, cx);
            }
            _ => self.add_project(window, cx),
        }
    }

    fn show_profile_menu(
        &mut self,
        id: ProfileId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.hub.read(cx).index.state.profiles.get(&id).cloned() else {
            return;
        };
        let (rename, remove) = (profile.name.clone(), profile.name.clone());
        let mut lines = vec![Line::new("Rename", move |shell, window, cx| {
            shell.ask_for(
                "Rename this profile",
                &rename,
                "Rename",
                move |shell, name, _, cx| {
                    let of = Named::Profile(id);
                    shell.change(Change::Name { of, name }, cx);
                },
                window,
                cx,
            );
        })];
        if profile.account.is_oauth_provider() || matches!(profile.account, Account::ChatGpt { .. })
        {
            lines.push(Line::new("Sign in again", move |shell, window, cx| {
                shell.sign_in_to(id, window, cx)
            }));
        } else if profile.account.provider_key().is_some() {
            lines.push(Line::new("Replace key…", move |shell, window, cx| {
                shell.ask_for_another_key(id, window, cx)
            }));
        }
        let index = &self.hub.read(cx).index;
        let sign_outs = compose::sign_outs(index, id).into_iter();
        let sign_outs: Vec<_> = sign_outs
            .map(|(names, command)| (format!("On {names}"), command))
            .collect();
        let kept = match profile.account {
            Account::Subscription { .. } if !sign_outs.is_empty() => {
                "You stay signed in on your devices. To sign out there too, run this first:"
            }
            _ => compose::what_stays(&profile.account),
        };
        let does = compose::what_removing_does(index, id);
        lines.push(Line {
            danger: true,
            ..Line::new("Remove…", move |shell, window, cx| {
                shell.confirm_removal(
                    format!("Remove {remove}?"),
                    format!("{does} {kept}"),
                    sign_outs.clone(),
                    "Remove profile",
                    then(move |shell, window, cx| {
                        shell.change(RemoveProfile { profile: id }, cx);
                        shell.leave_removed(Page::Profiles, window, cx);
                    }),
                    window,
                    cx,
                );
            })
        });
        self.show_menu(at, lines, window, cx);
    }
}
