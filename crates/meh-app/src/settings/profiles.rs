use crate::{
    groups::Grouped,
    logos,
    look::look,
    names::Named as _,
    over::{Line, then},
    rows::{Head, Row, chevron, group, needs_you, panel, section},
    settings::{
        search::Search,
        usage::{DAYS, meters},
    },
    shell::{At, Shell},
    ui::{self, Ring as _, Weight},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{compose, limits, sidebar::Page, words};
use meh_link::{
    place,
    shared::{Op, Profile},
};
use meh_proto::{
    id::{ProfileId, ProjectId},
    profile::{Account, Harness},
};

fn big_logo(harness: Harness, cx: &App) -> Svg {
    ui::agent(harness, &look(cx)).size(px(28.))
}

impl Shell {
    pub fn render_profiles(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let add = ui::button("add-profile", "Add profile", Weight::Main, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.add_profile(window, cx)));
        let profiles = self.hub.read(cx).index.state.profiles.clone();
        let mut profiles: Vec<_> = profiles.into_iter().collect();
        profiles.sort_by_key(|(_, profile)| profile.name.to_lowercase());
        let search = self.search_page(Page::Profiles, profiles.len(), window, cx);
        profiles.retain(|(_, profile)| {
            let account = words::account(profile.harness, &profile.account);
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
                .text_size(px(13.))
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
        let waits = compose::needs_sign_in(index, id);
        let used = self.used(id, cx).filter(|_| limits.is_empty() && !waits);
        let used = used.filter(|used| used.tokens > 0).map(|used| {
            let much = used.billed;
            let much = much.unwrap_or_else(|| format!("{} tokens", words::tokens(used.tokens)));
            ui::quiet(format!("{much} in {DAYS} days"), cx).flex_none()
        });
        let who = words::account(profile.harness, &profile.account);
        let sign_in = waits.then(|| {
            let button = ui::button(
                SharedString::from(format!("sign-in-{id}")),
                "Sign in",
                Weight::Plain,
                cx,
            )
            .on_click(cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                shell.sign_in_to(id, window, cx)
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
            .child(big_logo(profile.harness, cx))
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
            .children(used)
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
        let waits = compose::needs_sign_in(index, id);
        let sign_in = waits.then(|| {
            let button = ui::button("sign-in", "Sign in", Weight::Plain, cx).on_click(
                cx.listener(move |shell, _, window, cx| shell.sign_in_to(id, window, cx)),
            );
            let row = Row::new("Not signed in").lead(needs_you(cx));
            group([row.control(button).render(cx)])
        });
        let more = ui::more("profile", &self.spots, &self.holes, cx)
            .bg(look(cx).raise_2)
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("profile");
                shell.show_profile_menu(id, at, window, cx)
            }));
        let who = words::account(profile.harness, &profile.account);
        let head = Head::new(profile.name.clone())
            .below(self.at, &cx.weak_entity(), cx)
            .lead(big_logo(profile.harness, cx))
            .about(ui::quiet(who, cx).text_size(px(13.)));
        let mut content = vec![head.action(more).render()];
        content.extend(sign_in);
        content.extend(self.render_limits_of(id, &profile, cx));
        content.push(self.render_used(id, cx));
        content.push(group([self.group_row(Grouped::Profile(id), cx)]));
        if !profile.account.is_shared() {
            content.extend(self.render_signed_in_on(id, cx));
        }
        content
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
            match &profile.account {
                account if account.pays_per_use() => return None,
                Account::ChatGpt { .. } => {
                    let see = ui::button("chatgpt", "See in ChatGPT", Weight::Plain, cx)
                        .on_click(|_, _, cx| cx.open_url(words::CHATGPT_USAGE));
                    let words = "ChatGPT doesn't tell meh what's left.";
                    row.child(ui::quiet(words, cx)).child(see)
                }
                Account::Subscription { .. } if profile.harness == Harness::Antigravity => {
                    let words = "Antigravity only says when a limit is reached.";
                    row.child(ui::quiet(words, cx))
                }
                _ => row.child(ui::quiet("Shown after its first reply.", cx)),
            }
        };
        Some(section("Limits", [row]))
    }

    fn render_signed_in_on(&self, id: ProfileId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let workers = hub.index.workers.iter();
        let workers: Vec<_> = workers
            .filter(|(worker, info)| {
                info.profiles.contains(&id) || place::could_use(&hub.index.state, **worker, id)
            })
            .map(|(worker, info)| (*worker, info.online, info.profiles.contains(&id)))
            .collect();
        let rows = workers.into_iter().enumerate();
        let rows: Vec<_> = rows
            .map(|(at, (worker, is_online, is_in))| {
                let hub = self.hub.read(cx);
                let (name, icon) = (hub.device_name(worker), logos::device(hub, worker));
                let sign_in = (is_online && !is_in).then(|| {
                    ui::button(("sign-in-on", at), "Sign in", Weight::Plain, cx)
                        .aria_label(format!("Sign in on {name}"))
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.sign_in_on(worker, id, window, cx)
                        }))
                });
                let standing = match (is_online, is_in) {
                    (false, _) => "Offline",
                    (true, true) => "Signed in",
                    (true, false) => "",
                };
                Row::new(name)
                    .icon(icon, cx)
                    .faint(!is_online)
                    .state(standing, cx)
                    .show_some(sign_in)
                    .render(cx)
            })
            .collect();
        (!rows.is_empty()).then(|| section("Devices", rows))
    }

    pub fn new_thread_with(&mut self, id: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        let state = &self.hub.read(cx).index.state;
        let suits = |project: &ProjectId| place::allows(state, *project, id);
        let suiting: Vec<_> = state.projects.keys().copied().filter(suits).collect();
        let last = self.hub.read(cx).prefs.last_project;
        let project = compose::likely_project(suiting.iter().copied(), last);
        match (suiting.is_empty(), state.profiles.get(&id)) {
            (false, _) => {
                self.go(At::New(project), window, cx);
                self.composer.start.pick_profile(id);
                self.composer.choice = None;
                cx.notify();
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
                    shell.change(Op::ProfileName { id, name }, cx);
                },
                window,
                cx,
            );
        })];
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
            Account::ApiKey { .. } => "Your gateway deletes its copy of the key.",
            Account::AgentPlatform { .. } => "Google Cloud stays signed in on your devices.",
            Account::OnDevice { .. } => "Nothing changes on your devices.",
            Account::Subscription { .. } if sign_outs.is_empty() => {
                "The account stays signed in on your devices."
            }
            Account::Subscription { .. } => {
                "You stay signed in on your devices. To sign out there too, run this first:"
            }
        };
        let harness = profile.harness;
        let mut all = index.state.profiles.iter();
        let is_last = !all.any(|(other, its)| *other != id && its.harness == harness);
        let agent = if is_last && compose::is_anywhere(index, harness) {
            format!(
                " It's your last profile for {}, so meh removes its copy of that too.",
                harness.name()
            )
        } else {
            String::new()
        };
        lines.push(Line {
            danger: true,
            ..Line::new("Remove…", move |shell, window, cx| {
                shell.confirm_removal(
                    format!("Remove {remove}?"),
                    format!("Threads that use it can't take new turns.{agent} {kept}"),
                    sign_outs.clone(),
                    "Remove profile",
                    then(move |shell, window, cx| {
                        shell.change(Op::ProfileGone { id }, cx);
                        shell.leave_removed(Page::Profiles, window, cx);
                        if is_last {
                            shell.remove_agent(harness, cx);
                        }
                    }),
                    window,
                    cx,
                );
            })
        });
        self.show_menu(at, lines, window, cx);
    }
}
