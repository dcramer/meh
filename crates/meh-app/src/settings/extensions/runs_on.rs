use crate::{
    look::look,
    names::Named as _,
    over::Line,
    rows::{needs_you, panel},
    shell::{At, Shell},
    ui::{self, Ring as _, Weight},
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    extensions::devices::{Choice, Device, Does, Mark, Says, Where},
    system::{System, device_icon},
};
use meh_link::api::settings::Change;
use meh_proto::{extension::ExtensionId, id::DeviceId};

const LONGEST: Pixels = px(230.);
const SHORTEST_NAME: Pixels = px(110.);
const ICON: Pixels = px(15.);
const ACTION: Pixels = px(66.);
pub const ON_A_PAGE: Pixels = px(52.);
pub const IN_A_DIALOG: Pixels = px(46.);

pub fn mark(mark: Mark, cx: &App) -> Option<AnyElement> {
    match mark {
        Mark::Nothing => None,
        Mark::NeedsYou => Some(needs_you(cx).into_any_element()),
        Mark::Working => Some(ui::spinner(&look(cx))),
    }
}

pub fn said(
    says: &Says,
    id: impl Into<SharedString>,
    holes: &ui::Holes,
    cx: &App,
) -> Stateful<Div> {
    let id = id.into();
    let words = says.words.clone();
    div()
        .id(id.clone())
        .flex()
        .min_w_0()
        .max_w(LONGEST)
        .items_center()
        .gap(px(7.))
        .children(mark(says.mark, cx))
        .child(ui::quiet(words.clone(), cx).min_w_0().truncate())
        .tooltip(ui::tip(words, holes))
}

impl Shell {
    pub(super) fn where_it_runs(&self, id: ExtensionId, cx: &App) -> Option<Where> {
        Where::of(&self.hub.read(cx).index, id)
    }

    pub(super) fn select_where(
        &self,
        id: ExtensionId,
        its: &Where,
        key: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = format!("Runs on: {}", its.words);
        ui::select(key, None, its.words.clone(), &self.spots, cx)
            .aria_label(label)
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu(key);
                shell.show_where_menu(id, at, window, cx);
            }))
    }

    fn show_where_menu(
        &mut self,
        id: ExtensionId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(its) = self.where_it_runs(id, cx) else {
            return;
        };
        let line = |choice: Choice| {
            let change = choice.change;
            let choose = move |shell: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                shell.change_where(id, change.clone(), window, cx);
            };
            Line {
                on: choice.is_on,
                ..Line::new(choice.words, choose)
            }
        };
        let mut lines = vec![line(its.every)];
        if !its.tags.is_empty() {
            lines.push(Line::heading("Tagged"));
            lines.extend(its.tags.into_iter().map(line));
        }
        lines.push(Line::default());
        lines.push(line(its.only));
        self.show_menu(at, lines, window, cx);
    }

    fn change_where(
        &mut self,
        id: ExtensionId,
        change: Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut listed = self.listed_extensions(cx).into_iter();
        let name = listed.find(|it| it.id == id.as_str()).map(|it| it.name);
        let asks = format!("Turn off {} there?", name.unwrap_or_default());
        self.change_agents(change, asks, window, cx);
    }

    pub(super) fn device_rows(
        &self,
        id: ExtensionId,
        its: &Where,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let rows = its.devices.iter();
        rows.map(|device| self.where_row(id, its, device, height, cx))
            .collect()
    }

    fn where_row(
        &self,
        id: ExtensionId,
        its: &Where,
        device: &Device,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let index = &self.hub.read(cx).index;
        let icon = device_icon(index, device.id, System::of(index, device.id));
        let key = |what: &str| SharedString::from(format!("{what}-{}", device.id));
        let is_ticked = device.ticked == Some(true);
        let name = div()
            .min_w_0()
            .truncate()
            .when(is_ticked, |name| name.font_weight(FontWeight::MEDIUM))
            .when(!is_ticked, |name| name.text_color(look.quiet))
            .child(device.name.clone());
        let whose = div()
            .id(key("device"))
            .relative()
            .flex_1()
            .min_w(SHORTEST_NAME)
            .h_full()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(match device.ticked {
                Some(on) => ui::tick_box(key("tick"), on, cx).into_any_element(),
                None => div().flex_none().size(px(16.)).into_any_element(),
            })
            .child(ui::icon(icon).size(ICON).text_color(look.quiet))
            .child(name);
        let whose = match device.ticked {
            None => whose,
            Some(on) => {
                let change = its.ticks(id, device.id, !on);
                whose
                    .role(Role::CheckBox)
                    .aria_selected(on)
                    .named(device.name.clone())
                    .tab_index(0)
                    .cursor_pointer()
                    .rounded(px(6.))
                    .ring(look.focus)
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.change_where(id, change.clone(), window, cx);
                    }))
            }
        };
        let says = (!device.says.words.is_empty())
            .then(|| said(&device.says, key("says"), &self.holes, cx));
        panel(cx)
            .id(key("row"))
            .flex_nowrap()
            .h(height)
            .py(px(0.))
            .gap(px(14.))
            .child(whose)
            .children(says)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .w(ACTION)
                    .children(self.what_it_does(id, device, cx)),
            )
    }

    fn what_it_does(
        &self,
        id: ExtensionId,
        device: &Device,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (on, name) = (device.id, &device.name);
        let button = |words: &'static str, label: String, cx: &App| {
            let key = SharedString::from(format!("does-{on}"));
            ui::button_named(key, label, words, Weight::Plain, cx)
        };
        Some(match device.does {
            Does::Nothing => return None,
            Does::SetUp => button("Set up", format!("Set up {name}"), cx)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.fix_in_dialog(id, on, window, cx);
                }))
                .into_any_element(),
            Does::Open(thread) => button("Open", format!("Open the thread on {name}"), cx)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.go(At::Thread(thread), window, cx);
                }))
                .into_any_element(),
            Does::CheckAgain if device.is_checking => div()
                .flex()
                .flex_none()
                .size(px(28.))
                .items_center()
                .justify_center()
                .child(ui::spinner(&look(cx)))
                .into_any_element(),
            Does::CheckAgain => {
                let icon = ui::icon("refresh-cw").text_color(look(cx).quiet);
                let key = SharedString::from(format!("does-{on}"));
                let label = format!("Check {name} again");
                ui::icon_button_with(icon, key, label, &self.holes, cx)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.check_extension(id, on, cx);
                    }))
                    .into_any_element()
            }
        })
    }

    pub(super) fn is_online(&self, device: DeviceId, cx: &App) -> bool {
        self.hub.read(cx).index.device(device).is_there()
    }
}
