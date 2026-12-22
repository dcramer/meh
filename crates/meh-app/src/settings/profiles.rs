mod agent;
mod key;
mod models;

pub use models::{SEARCH, Unfolded};

use crate::{
    groups::Grouped,
    look::{button_ground, look},
    names::Named as _,
    over::{Line, then},
    rows::{Head, Row, chevron, group, needs_you, panel, section},
    settings::{meters::meters, search::Search},
    shell::{At, Shell},
    ui::{self, Ring as _, Weight},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    agents::turning_on, compose, harness, limits, provider_keys, sidebar::Page, sign_ins,
    usage::DAYS_SHOWN, words,
};
use meh_link::{
    api::{
        profiles::RemoveProfile,
        settings::{Change, Named},
        sign_ins::SignInTo,
    },
    place,
    shared::Profile,
};
use meh_proto::{
    extension::ExtensionId,
    id::{ProfileId, ProjectId},
    profile::{Account, Harness},
};

fn big(logo: Svg) -> Svg {
    logo.size(px(28.))
}

fn big_logo(harness: Harness, cx: &App) -> Svg {
    big(ui::agent(harness, &look(cx)))
}

fn names(agents: &[Harness]) -> String {
    let names = agents.iter().map(|agent| agent.name().to_owned());
    words::all(&names.collect::<Vec<_>>())
}

impl Shell {
    pub fn render_profiles(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let add = ui::button("add-profile", "Add profile", Weight::Main, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.add_profile(window, cx)));
        let profiles = provider_keys::listed(&self.hub.read(cx).index.state).into_iter();
        let mut profiles: Vec<_> = profiles.map(|(id, its)| (id, its.clone())).collect();
        let search = self.search_page(Page::Profiles, profiles.len(), window, cx);
        profiles.retain(|(_, profile)| {
            let account = words::pays_with(&self.hub.read(cx).index.state, profile);
            search.finds(&profile.name, &[Some(&account), profile.group.as_deref()])
        });
        let cards: Vec<_> = profiles
            .into_iter()
            .map(|(id, profile)| self.render_card(id, profile, cx))
            .collect();
        let mut content = vec![Head::new("Profiles").action(add).render()];
        let is_searched = search.is_on();
        content.extend(search.field);
        content.push(if cards.is_empty() && is_searched {
            Search::nothing(cx)
        } else if cards.is_empty() {
            let words = "A profile is an agent and the account it uses, such as Claude with your work account.";
            ui::quiet(words, cx)
                .text_size(ui::CONTROL)
                .line_height(relative(1.5))
                .into_any_element()
        } else {
            group(cards)
        });
        content
    }

    fn render_card(
        &self,
        id: ProfileId,
        profile: Profile,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let index = &self.hub.read(cx).index;
        let limits = limits::limits(index, id, &[], meh_client::now_ms()).windows;
        let waits = index.profile(id, meh_client::now_ms()).needs_sign_in;
        let wanted = sign_ins::of_profile(index, id).first().copied();
        let used = self.used(id, cx).filter(|_| limits.is_empty() && !waits);
        let used = used.filter(|used| used.tokens > 0).map(|used| {
            let much = used.billed;
            let much = much.unwrap_or_else(|| format!("{} tokens", words::tokens(used.tokens)));
            ui::quiet(format!("{much} in {DAYS_SHOWN} days"), cx).flex_none()
        });
        let key = profile.account.provider_key();
        let left = key
            .filter(|_| !waits)
            .and_then(|key| self.credit_of(key, cx));
        let left = left.map(|left| ui::quiet(left, cx).flex_none());
        let used = used.filter(|_| left.is_none());
        let who = words::pays_with(&self.hub.read(cx).index.state, &profile);
        let sign_in = (waits || wanted.is_some()).then(|| {
            let button = ui::button(
                SharedString::from(format!("sign-in-{id}")),
                sign_ins::button(&profile.account),
                Weight::Plain,
                cx,
            )
            .on_click(cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                match wanted {
                    Some(to) => shell.sign_in_wanted(to, window, cx),
                    None => shell.sign_in_to(id, window, cx),
                }
            }));
            let keep = |_: &MouseDownEvent, _: &mut Window, cx: &mut App| cx.stop_propagation();
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(12.))
                .on_mouse_down(MouseButton::Left, keep)
                .child(needs_you(cx))
                .child(button)
        });
        let top = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(self.key_logo(&profile, cx))
            .child(
                div()
                    .flex_1()
                    .min_w(px(200.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .line_height(relative(1.3))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(profile.name.clone()),
                    )
                    .child(ui::quiet(who, cx)),
            )
            .children(left)
            .children(used)
            .children(match key {
                Some(key) => Some(self.agents_of_key(key, cx).into_any_element()),
                None => {
                    let mark = self.agent_mark(id, profile.harness, cx);
                    mark.map(IntoElement::into_any_element)
                }
            })
            .children(profile.group.map(|group| ui::tag(group, true, cx)))
            .children(sign_in);
        let top = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(top)
            .child(chevron(cx));
        panel(cx)
            .id(SharedString::from(id.to_string()))
            .role(Role::Link)
            .named(profile.name)
            .relative()
            .tab_index(0)
            .p(px(16.))
            .gap(px(16.))
            .cursor_pointer()
            .hover(|style| style.bg(look.raise_2))
            .ring(look.focus)
            .on_click(
                cx.listener(move |shell, _, window, cx| shell.go(At::Profile(id), window, cx)),
            )
            .child(top)
            .when(!limits.is_empty() && !waits, |card| {
                card.child(meters(id, limits, cx))
            })
    }

    pub fn render_profile(&self, id: ProfileId, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
            return self.render_key((id, key), &profile, more.into_any_element(), cx);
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
        let who = words::pays_with(&self.hub.read(cx).index.state, &profile);
        let head = Head::new(profile.name.clone())
            .below(self.at, &cx.weak_entity(), cx)
            .lead(big_logo(profile.harness, cx))
            .about(ui::quiet(who, cx).text_size(ui::CONTROL));
        let mut content = vec![head.action(more).render()];
        content.extend(self.why_its_off(id, cx));
        content.extend(sign_in);
        content.extend(self.render_limits_of(id, &profile, cx));
        content.push(self.render_used(id, cx));
        content.push(group([self.group_row(Grouped::Profile(id), cx)]));
        content.extend(self.render_agent(profile.harness, cx));
        content
    }

    fn why_its_off(&self, id: ProfileId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        let change = turning_on(index, id)?;
        let why = place::why_off(index, None, id)?;
        let turn_on = ui::button("turn-on", "Turn on", Weight::Plain, cx)
            .on_click(cx.listener(move |shell, _, _, cx| shell.change(change.clone(), cx)));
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
            let says = match place::why_off(index, None, id) {
                Some(why) => why,
                None if seen.needs_sign_in && key.is_some() => "Needs another key".to_owned(),
                None if seen.needs_sign_in => "Not signed in".to_owned(),
                None => match key {
                    Some(key) => self.credit_of(key, cx).unwrap_or_default(),
                    None => words::room(seen.room_with(""), now),
                },
            };
            Row::new(its.name.clone())
                .lead(self.key_logo(its, cx))
                .detail(words::pays_with(&index.state, its))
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
        let windows = limits::limits(index, id, &[], meh_client::now_ms()).windows;
        let row = if !windows.is_empty() {
            let row = panel(cx).p(px(16.));
            row.child(meters(id, windows, cx)).id("limits")
        } else {
            let row = panel(cx).min_h(px(52.)).justify_between().id("limits");
            if profile.account.pays_per_use() {
                return None;
            }
            if let Some(elsewhere) = harness::limits_seen_elsewhere(&profile.account) {
                let on = elsewhere.on;
                let see = ui::button("elsewhere", format!("See in {on}"), Weight::Plain, cx)
                    .on_click(|_, _, cx| cx.open_url(elsewhere.page));
                let words = format!("{on} doesn't tell meh what's left.");
                row.child(ui::quiet(words, cx)).child(see)
            } else {
                row.child(ui::quiet("Shown after its first reply.", cx))
            }
        };
        Some(section("Limits", [row]))
    }

    pub fn new_thread_with(&mut self, id: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        let state = &self.hub.read(cx).index.state;
        let suits = |project: &ProjectId| place::suits(state, *project, id);
        let suiting: Vec<_> = state.projects.keys().copied().filter(suits).collect();
        let last = self.hub.read(cx).prefs.last_project;
        let project = compose::likely_project(state, suiting.iter().copied(), last);
        match (suiting.is_empty(), state.profiles.get(&id)) {
            (false, _) => {
                self.go(At::New(project), window, cx);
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
        if profile.account.provider_key().is_some() {
            lines.push(Line::new("Replace key…", move |shell, window, cx| {
                shell.ask_for_another_key(id, window, cx)
            }));
        }
        if matches!(profile.account, Account::ChatGpt { .. }) {
            lines.push(Line::new("Sign in again", move |shell, window, cx| {
                shell.sign_in_to(id, window, cx)
            }));
        }
        let index = &self.hub.read(cx).index;
        let sign_outs = compose::sign_outs(index, id).into_iter();
        let sign_outs: Vec<_> = sign_outs
            .map(|(names, command)| (format!("On {names}"), command))
            .collect();
        let kept = match profile.account {
            Account::ChatGpt { .. } => "Your gateway signs out of ChatGPT.",
            Account::ApiKey { .. } | Account::Provider { .. } => {
                "Your gateway deletes its copy of the key."
            }
            Account::AgentPlatform { .. } => "Google Cloud stays signed in on your devices.",
            Account::OnDevice { .. } => "Nothing changes on your devices.",
            Account::Subscription { .. } if sign_outs.is_empty() => {
                "The account stays signed in on your devices."
            }
            Account::Subscription { .. } => {
                "You stay signed in on your devices. To sign out there too, run this first:"
            }
        };
        let of = profile.account.provider_key();
        let within = of.map(|key| provider_keys::agents_on(&index.state, key));
        let within = match within.unwrap_or_default().as_slice() {
            [] => String::new(),
            on => format!(" in {}", names(on)),
        };
        let last = compose::last_of(index, id);
        let agent = match last.len() {
            0 => String::new(),
            many => {
                let that = if many == 1 { "that" } else { "those" };
                let of = names(&last);
                format!(" It's your last profile for {of}, so meh removes its copy of {that} too.")
            }
        };
        lines.push(Line {
            danger: true,
            ..Line::new("Remove…", move |shell, window, cx| {
                shell.confirm_removal(
                    format!("Remove {remove}?"),
                    format!("Threads that use it{within} can't go any further.{agent} {kept}"),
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
