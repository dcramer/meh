use crate::{
    engraving::Sky,
    face::Face,
    hub::Status,
    logos,
    look::{SLAB, look},
    names::{self, Named as _},
    over::Line,
    setup::{
        OnGitHub, Pick, Setup, Step,
        let_in::{ANOTHER_WAY_IN, LetIn, place_name},
        online,
        reach::NAME_OR_LINK,
        stage::Stage,
    },
    shell::{GAP, Shell},
    titlebar,
    ui::{self, Ring as _, Weight, busy, field, heading, sentence, text, trouble_line},
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, input::Input};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{find::is_many, words};
use meh_desktop::{
    setup::{self, Offer},
    standing::Standing,
    wsl,
};
use meh_link::{api::WorkerInfo, client};
use meh_proto::id::DeviceId;

const FACE_WIDTH: Pixels = px(440.);
const ROOM_FOR_A_FACE: Pixels = px(900.);
const ROOM_TO_SPARE: Pixels = px(700.);
const CORNER: Pixels = px(10.);
const MANY_SYSTEMS: usize = 4;
const MOST_OFFERS: usize = 100;

pub fn own_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "Mac"
    } else if wsl::is_here() {
        "PC"
    } else {
        "device"
    }
}

pub fn group(rows: Vec<Stateful<Div>>) -> Div {
    let last = rows.len().saturating_sub(1);
    let rows = rows.into_iter().enumerate().map(|(at, row)| {
        row.when(at == 0, |row| row.rounded_t(CORNER))
            .when(at == last, |row| row.rounded_b(CORNER))
    });
    div().flex().flex_col().gap(px(1.)).children(rows)
}

fn plain_row(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(12.))
        .min_h(px(60.))
        .px(px(15.))
        .py(px(10.))
        .bg(look.raise)
        .ring(look.focus)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title.into()))
                .child(
                    div()
                        .text_color(look.quiet)
                        .text_size(px(13.))
                        .line_height(relative(1.45))
                        .child(detail.into()),
                ),
        )
}

pub fn answer(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    is_off: bool,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let title = title.into();
    plain_row(id, title.clone(), detail, cx)
        .role(Role::Button)
        .named(title)
        .tab_index(0)
        .children(names::off(is_off))
        .when(!is_off, |row| {
            row.cursor_pointer().hover(|style| style.bg(look.raise_2))
        })
}

pub fn chevron(cx: &App) -> Svg {
    ui::icon("chevron-right")
        .size(px(14.))
        .text_color(look(cx).quiet)
}

impl Shell {
    pub fn render_first_run(
        &mut self,
        face: &Entity<Face>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(setup) = self.page_of_setup() else {
            return div().into_any_element();
        };
        let content = match &setup.step {
            Step::Welcome => return self.render_welcome(face, window, cx),
            _ if setup.stage == Stage::CutOff => self.render_cut_off(cx),
            Step::Another { .. } => self.render_another(cx),
            Step::Bring(_) => {
                let (title, mut content) = self.render_bring(cx);
                let trouble = setup.trouble.as_ref();
                let trouble = trouble.map(|trouble| trouble_line(trouble, cx));
                let at = content.len().saturating_sub(1);
                content.splice(at..at, trouble);
                content.insert(0, heading(title).into_any_element());
                content
            }
            Step::Project { .. } => {
                let mut content = self.render_which_project("Which project?", cx);
                content.extend(self.why_tailscale(cx));
                content
            }
            _ => self.render_where_agents_run(cx),
        };
        let size = window.viewport_size();
        let is_roomy = size.height >= ROOM_TO_SPARE;
        let (look, sky) = (look(cx), face.read(cx).sky());
        let is_day = face.read(cx).is_day();
        let is_ours = titlebar::is_ours(window);
        let edge = || div().flex_grow(1.).flex_shrink_0().min_h(px(28.));
        let questions = div()
            .id("setup")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scrollbar()
            .id("setup")
            .flex()
            .flex_col()
            .items_center()
            .px(px(40.))
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .pt(if cfg!(target_os = "macos") {
                        px(44.)
                    } else if is_ours {
                        px(0.)
                    } else {
                        px(28.)
                    })
                    .font_family(SLAB)
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .text_size(px(22.))
                    .line_height(relative(1.))
                    .child("meh"),
            )
            .child(edge())
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .max_w(px(520.))
                    .when(is_roomy, |content| content.min_h(px(440.)))
                    .flex()
                    .flex_col()
                    .gap(px(20.))
                    .children(content),
            )
            .child(edge());
        let questions = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .when(is_ours, |side| {
                side.child(div().flex_none().h(px(GAP + titlebar::HEADER)))
            })
            .child(questions);
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .bg(look.ink)
            .child(questions)
            .when(size.width >= ROOM_FOR_A_FACE, |row| {
                row.child(
                    div()
                        .flex_none()
                        .w(FACE_WIDTH)
                        .h_full()
                        .overflow_hidden()
                        .bg(sky.ground)
                        .when(!is_day, |side| side.border_l_1().border_color(look.raise))
                        .child(face.clone()),
                )
            })
            .into_any_element()
    }

    pub fn sky_in_the_corner(&self, window: &Window, cx: &App) -> Option<Sky> {
        let face = self.page_of_setup()?.face.as_ref()?;
        let is_there = self.is_welcoming() || window.viewport_size().width >= ROOM_FOR_A_FACE;
        is_there.then(|| face.read(cx).sky())
    }

    fn render_cut_off(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hub = self.hub.read(cx);
        if let Status::Offline(why) = &hub.status {
            return self.cant_reach(&why.clone(), cx);
        }
        let name = hub.gateway_name();
        vec![
            heading(format!("Connecting to {name}")).into_any_element(),
            busy("Waiting for it to answer", cx),
        ]
    }

    fn render_where_agents_run(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(setup) = &self.setup else {
            return vec![];
        };
        let own = own_name();
        let mut rows = vec![];
        for (at, (place, gateway)) in setup.gateways_known_here().into_iter().enumerate() {
            let detail = match &place {
                Pick::Here => format!("{} already runs threads for it.", place_name(&place)),
                Pick::Wsl(system) => format!("{system} already runs threads for it."),
            };
            let title = format!("Connect to {}", gateway.name);
            rows.push(
                answer(("known", at), title, detail, setup.waiting, cx)
                    .when(setup.waiting, |row| row.opacity(0.5))
                    .child(chevron(cx))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.ask_to_be_let_in(gateway.clone(), window, cx)
                    })),
            );
        }
        let mut leaves_one = vec![];
        let mut add = |rows: &mut Vec<_>, place: Pick, at, cx: &mut Context<Self>| {
            let row = self.place(setup, place.clone(), at, cx);
            match setup.belongs_to(&place) {
                Some(_) => leaves_one.push(row),
                None => rows.push(row),
            }
        };
        if !wsl::is_here() {
            add(&mut rows, Pick::Here, 0, cx);
        }
        let mut systems: Vec<_> = setup.systems.iter().flatten().collect();
        systems.sort_by_key(|system| (system.standing.is_none(), !system.is_default));
        let known = systems.iter().filter(|it| it.standing.is_some()).count();
        let hidden = match setup.shows_every_system || systems.len() < MANY_SYSTEMS {
            true => 0,
            false => systems.len() - known.max(1),
        };
        systems.truncate(systems.len() - hidden);
        for (at, system) in systems.into_iter().enumerate() {
            add(&mut rows, Pick::Wsl(system.name.clone()), at + 1, cx);
        }
        if hidden > 0 {
            let what = format!("{hidden} more on this PC.");
            rows.push(
                answer(
                    "more-systems",
                    "Another WSL system",
                    what,
                    setup.waiting,
                    cx,
                )
                .when(setup.waiting, |row| row.opacity(0.5))
                .child(chevron(cx))
                .on_click(cx.listener(|shell, _, _, cx| {
                    if let Some(setup) = shell.setup.as_mut().filter(|it| !it.waiting) {
                        setup.shows_every_system = true;
                    }
                    cx.notify();
                })),
            );
        }
        if setup.systems.is_none() {
            let looking = plain_row("looking", "This PC", "Looking for WSL", cx)
                .child(ui::spinner("looking-mark", &look(cx)));
            rows.push(looking);
        }
        if wsl::is_here() && setup.systems.as_ref().is_some_and(Vec::is_empty) {
            let how = "Needs WSL. Run this in a terminal, then open meh again.";
            let install = self.command_box("wsl --install".into(), cx);
            rows.push(
                plain_row("no-wsl", "This PC", how, cx)
                    .flex_col()
                    .items_stretch()
                    .child(install),
            );
        }
        let waiting = setup.waiting;
        let this = if own == "device" { "one" } else { own };
        let reach = format!(
            "One that stays on and this {this} can reach, such as a server. Or one that has meh already."
        );
        rows.push(
            answer("elsewhere", "Another device", reach, waiting, cx)
                .when(waiting, |row| row.opacity(0.5))
                .child(chevron(cx))
                .on_click(
                    cx.listener(|shell, _, window, cx| shell.run_agents_elsewhere(window, cx)),
                ),
        );
        rows.extend(leaves_one);
        let mut content = vec![
            heading("Where should your agents run?").into_any_element(),
            group(rows).into_any_element(),
        ];
        if let Some(gateway) = &setup.leaving {
            let what = match self.is_connected(cx) {
                true => format!("You decide next if what's on {gateway} moves there too."),
                false => format!(
                    "Settings, API keys and sign-ins stay on {gateway}. Threads on your other devices come along once those devices join."
                ),
            };
            content.insert(1, text(what, cx).into_any_element());
        }
        if let Some(on) = setup.shares {
            let switch = ui::switch("share", "Share diagnostics", on, cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.share_from_the_start(!on, cx)));
            content.push(
                div()
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("Share diagnostics"),
                            )
                            .child(
                                text(
                                    "Crashes, errors, what you open and how long it takes. Never your messages, code or commands.",
                                    cx,
                                )
                                .text_size(px(13.)),
                            ),
                    )
                    .child(switch)
                    .into_any_element(),
            );
        }
        if setup.leaving.is_some() {
            let back = ui::button("stay", "Back", Weight::Plain, cx)
                .when(waiting, |button| button.opacity(0.5))
                .children(names::off(waiting))
                .on_click(cx.listener(|shell, _, window, cx| shell.stay(window, cx)));
            content.push(div().flex().child(back).into_any_element());
        }
        content
    }

    fn place(&self, setup: &Setup, pick: Pick, at: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let look = look(cx);
        let is_picked = setup.picked.as_ref() == Some(&pick);
        let name = place_name(&pick);
        let has_a_gateway = setup.standing_of(&pick) == Some(&Standing::Gateway);
        let (title, detail) = match setup.belongs_to(&pick) {
            Some(gateway) => (
                format!("{name}, without {}", gateway.name),
                format!(
                    "If {} is gone for good. Threads here stay here.",
                    gateway.name
                ),
            ),
            None if has_a_gateway => (name, "Has meh already. This app connects to it.".into()),
            None if wsl::is_here() => (name, "Simplest. Threads stop when this PC sleeps.".into()),
            None => (name, "Simplest. Threads stop when it sleeps.".into()),
        };
        let id = ("where", at);
        match &setup.trouble {
            Some(trouble) if is_picked && !setup.waiting => {
                let again = ui::button("again", "Try again", Weight::Plain, cx).on_click(
                    cx.listener(move |shell, _, _, cx| shell.run_agents_on(pick.clone(), cx)),
                );
                plain_row(id, title, sentence(trouble), cx)
                    .role(Role::Alert)
                    .child(again)
            }
            trouble if is_picked && setup.waiting => {
                let doing = trouble.as_deref().unwrap_or(match has_a_gateway {
                    true => "Has meh already. Connecting to it",
                    false => "Setting it up",
                });
                plain_row(id, title, doing.to_owned(), cx).child(ui::spinner("setting-up", &look))
            }
            _ => answer(id, title, detail, setup.waiting, cx)
                .when(setup.waiting, |row| row.opacity(0.5))
                .child(chevron(cx))
                .on_click(
                    cx.listener(move |shell, _, _, cx| shell.run_agents_on(pick.clone(), cx)),
                ),
        }
    }

    fn render_another(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(setup) = &self.setup else {
            return vec![];
        };
        let Step::Another {
            code,
            by_hand,
            let_in,
            ..
        } = &setup.step
        else {
            return vec![];
        };
        let by_hand = *by_hand;
        let is_reaching = setup.reaching.is_some();
        let waiting = setup.waiting && !is_reaching;
        let is_let_in = setup.stage.is_let_in();
        let back = ui::button("start-over", "Back", Weight::Plain, cx)
            .when(is_let_in, |button| button.opacity(0.5))
            .children(names::off(is_let_in))
            .on_click(cx.listener(move |shell, _, window, cx| match is_reaching {
                true => shell.stop_reaching(window, cx),
                false => shell.back_to_choose(cx),
            }));
        let foot = div().flex().items_center().gap(px(8.)).child(back);
        if let Some((title, mut content, buttons)) = self.render_reaching(cx) {
            content.insert(0, heading(title).into_any_element());
            content.push(foot.children(buttons).into_any_element());
            return content;
        }
        let title = let_in.as_ref().map(LetIn::title);
        let title = title.unwrap_or_else(|| "Connect to another device".to_owned());
        let mut content = vec![heading(title).into_any_element()];
        if let Some(let_in) = let_in {
            content.extend(self.render_let_in(let_in, code, cx));
        }
        let typed = setup.field.read(cx).value();
        let is_link = setup::is_an_address(typed.trim());
        let read = client::read_invitation(&typed).filter(|_| is_link);
        let lacks_code = !by_hand && read.is_some_and(|(_, code)| code.is_none());
        if by_hand {
            let command = self.install_command(|it| it.gateway_command(code), cx);
            content.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(ui::label("Run this on it, in any terminal", cx))
                    .child(command)
                    .child(ui::quiet("If it has meh already: meh setup code", cx))
                    .into_any_element(),
            );
        }
        let name = match by_hand {
            true => "Then paste the link it prints",
            false if let_in.is_some() => ANOTHER_WAY_IN,
            false => NAME_OR_LINK,
        };
        content.push(field(name, &setup.field, cx));
        if lacks_code {
            content.push(field("And the code that goes with it", &setup.second, cx));
        }
        content.extend(
            setup
                .trouble
                .as_ref()
                .map(|trouble| trouble_line(trouble, cx)),
        );
        let connect = match &setup.trouble {
            _ if waiting => "Connecting",
            Some(_) => "Try again",
            None => "Connect",
        };
        let other = match by_hand {
            true => "Use SSH instead",
            false => "Use a command",
        };
        let other = ui::button("by-hand", other, Weight::Quiet, cx)
            .text_color(look(cx).quiet)
            .when(waiting, |button| button.opacity(0.5))
            .children(names::off(waiting))
            .on_click(cx.listener(|shell, _, window, cx| {
                let Some(setup) = shell.setup.as_mut().filter(|setup| !setup.waiting) else {
                    return;
                };
                setup.trouble = None;
                let mut like = "atlas";
                if let Step::Another { by_hand, .. } = &mut setup.step {
                    *by_hand = !*by_hand;
                    if *by_hand {
                        like = "https://…";
                    }
                }
                let by_hand = matches!(setup.step, Step::Another { by_hand: true, .. });
                setup.start_typing(like, window, cx);
                if by_hand {
                    shell.open_installer(cx);
                }
                cx.notify();
            }));
        content.push(
            foot.when(!typed.trim().is_empty(), |foot| {
                foot.child(self.next_button(connect, true, cx))
            })
            .child(div().flex_1())
            .children(let_in.is_none().then_some(other))
            .into_any_element(),
        );
        content
    }

    fn later_button(&self, waiting: bool, cx: &Context<Self>) -> Stateful<Div> {
        ui::button("later", "I'll do this later", Weight::Quiet, cx)
            .flex_none()
            .text_color(look(cx).quiet)
            .when(waiting, |button| button.opacity(0.5))
            .children(names::off(waiting))
            .on_click(cx.listener(move |shell, _, window, cx| {
                if !waiting {
                    shell.start_without_a_project(window, cx);
                }
            }))
    }

    pub fn render_which_project(
        &self,
        title: &'static str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(setup) = self.page_of_setup() else {
            return vec![];
        };
        let Step::Project {
            worker,
            found,
            on_github,
            chosen,
        } = &setup.step
        else {
            return vec![];
        };
        let which_device = self.which_device(*worker, cx);
        let hub = self.hub.read(cx);
        let later = setup
            .is_first_run()
            .then(|| self.later_button(setup.waiting, cx));
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .child(heading(title))
            .children(later);
        let mut content = vec![head.into_any_element()];
        content.extend(which_device);
        let box_name = "Search, or paste a GitHub URL or a folder's path";
        content.push(
            names::field(
                box_name,
                Input::new(&setup.field).large().aria_label(box_name),
            )
            .into_any_element(),
        );
        content.extend(
            setup
                .trouble
                .as_ref()
                .map(|trouble| trouble_line(trouble, cx)),
        );
        let info = worker.and_then(|worker| hub.index.workers.get(&worker));
        let problems = info.into_iter().flat_map(WorkerInfo::device_problems);
        content.extend(problems.map(|problem| trouble_line(problem, cx)));

        let typed = setup.field.read(cx).value();
        let mut offers = self.project_offers(cx);
        let more = offers.len().saturating_sub(MOST_OFFERS);
        offers.truncate(MOST_OFFERS);
        let looking = match (worker, found) {
            (None, _) => Some("Waiting for a device"),
            (Some(_), None) => Some("Looking for git repos"),
            _ if matches!(on_github, OnGitHub::Asked) => Some("Asking GitHub for your repos"),
            _ => None,
        };
        let waiting = setup.waiting;
        let trouble = on_github.trouble();
        let is_sure = setup.trouble.is_none() && trouble.is_none();
        if offers.is_empty() && looking.is_none() && is_sure {
            let has_some = found.as_ref().is_some_and(|found| !found.is_empty())
                || !on_github.all().is_empty();
            let words = match (typed.trim().is_empty(), has_some) {
                (true, true) => "Every repo here is a project already.",
                (true, false) => "No repos here yet.",
                (false, _) => "No matches.",
            };
            content.push(text(words, cx).into_any_element());
        }
        if !offers.is_empty() {
            let rows = self.offer_rows(offers, !typed.trim().is_empty(), waiting, chosen, cx);
            let more = (more > 0).then(|| {
                let words = format!("{more} more. Type to find them.");
                text(words, cx).px(px(15.)).py(px(10.))
            });
            content.push(
                div()
                    .id("offers")
                    .h_auto()
                    .max_h(px(380.))
                    .overflow_y_scrollbar()
                    .id(format!("offers for {typed}"))
                    .child(rows)
                    .children(more)
                    .into_any_element(),
            );
        }
        content.extend(looking.map(|words| busy(words, cx)));
        let trouble = trouble.filter(|why| setup.trouble.as_deref() != Some(*why));
        content.extend(trouble.map(|why| trouble_line(why, cx)));
        content.extend(self.offer_new(*worker, typed.trim(), waiting, cx));
        content.extend(self.offer_to_sign_in(waiting, cx));
        content
    }

    fn offer_rows(
        &self,
        offers: Vec<Offer>,
        is_typed: bool,
        waiting: bool,
        chosen: &Option<Offer>,
        cx: &mut Context<Self>,
    ) -> Div {
        let look = look(cx);
        let now = meh_client::now_ms();
        let rows = offers.into_iter().enumerate().map(|(at, offer)| {
            let is_chosen = waiting && chosen.as_ref() == Some(&offer);
            let (title, detail) = described(&offer);
            let used_ms = offer.last_used_ms();
            let used = (used_ms > 0).then(|| {
                div()
                    .flex_none()
                    .text_color(look.quiet)
                    .text_size(px(12.))
                    .child(words::ago(used_ms, now))
            });
            let is_next = at == 0 && is_typed;
            answer(("offer", at), title, detail, waiting, cx)
                .when(is_next, |row| row.bg(look.raise_2))
                .when(waiting && !is_chosen, |row| row.opacity(0.5))
                .when(!is_chosen, |row| row.children(used))
                .when(is_chosen, |row| row.child(ui::spinner("adding", &look)))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.take_offer(offer.clone(), window, cx)
                }))
        });
        group(rows.collect())
    }

    fn offer_to_sign_in(&self, waiting: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let github = &self.hub.read(cx).index.github;
        if github.is_signed_in() || github.cannot_sign_in {
            return None;
        }
        let why = match github.is_over {
            true => "Its sign-in ran out.",
            false => "Lists your repos here.",
        };
        let row = answer("github", "Sign in to GitHub", why, waiting, cx)
            .when(waiting, |row| row.opacity(0.5))
            .child(chevron(cx))
            .on_click(cx.listener(move |shell, _, window, cx| {
                if !waiting {
                    shell.sign_in_to_github(window, cx);
                }
            }));
        Some(group(vec![row]).into_any_element())
    }

    pub(super) fn which_device(
        &self,
        on: Option<DeviceId>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let devices = online(hub);
        if is_many(devices.len()) {
            return Some(self.which_of_many_devices(on, cx));
        }
        let places = devices.iter().enumerate().map(|(at, &id)| {
            let name = format!("On {}", hub.device_name(id));
            ui::choice(("place", at), name, on == Some(id), cx).on_click(
                cx.listener(move |shell, _, window, cx| shell.choose_device(id, window, cx)),
            )
        });
        let places = div().flex().flex_wrap().gap(px(4.)).children(places);
        (devices.len() > 1).then(|| places.into_any_element())
    }

    fn choose_device(&mut self, id: DeviceId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(setup) = &mut self.setup
            && let Step::New(making) = &mut setup.step
        {
            making.worker = Some(id);
            setup.trouble = None;
            setup.field.update(cx, |field, cx| field.focus(window, cx));
            return cx.notify();
        }
        self.look_for_projects_on(id, window, cx);
    }

    fn which_of_many_devices(&self, on: Option<DeviceId>, cx: &mut Context<Self>) -> AnyElement {
        let name = on.map(|id| self.hub.read(cx).device_name(id));
        let words = name.map_or_else(|| "Choose a device".into(), |name| format!("On {name}"));
        let select = ui::select("place", None, words, &self.spots, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                let hub = shell.hub.read(cx);
                let line = |id: DeviceId| Line {
                    icon: Some(logos::device(hub, id)),
                    on: on == Some(id),
                    ..Line::new(hub.device_name(id), move |shell, window, cx| {
                        shell.choose_device(id, window, cx)
                    })
                };
                let mut lines: Vec<_> = online(hub).into_iter().map(line).collect();
                lines.sort_by_key(|line| line.title.to_lowercase());
                let at = shell.spots.menu_from_the_left("place");
                shell.show_menu_of("devices", at, lines, window, cx);
            },
        ));
        div().flex().child(select).into_any_element()
    }
}

fn described(offer: &Offer) -> (String, String) {
    match offer {
        Offer::Found(found) => (found.name.clone(), setup::folder_of(found)),
        Offer::GitHub(there) => {
            let from = format!("{} on GitHub", there.name);
            (setup::name_of(&there.name), from)
        }
        Offer::Clone { remote, .. } => {
            let from = if remote.contains("github.com") {
                "From GitHub, when its first thread starts"
            } else {
                "When its first thread starts"
            };
            let title = format!("Clone {}", setup::owner_and_name(remote));
            (title, from.into())
        }
        Offer::Folder { name, path } => (format!("Add {name}"), path.clone()),
    }
}
