use crate::{
    look::look,
    rows::{needs_you, panel},
    shell::{At, Shell},
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_client::{
    extensions::devices::{Device, Does, Mark, Says, Where},
    picker::Choice,
    system::{System, device_icon},
};
use meh_link::api::{extensions::RunsOn, settings::Change};
use meh_proto::extension::ExtensionId;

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

fn said(says: &Says, id: impl Into<SharedString>, holes: &ui::Holes, cx: &App) -> Stateful<Div> {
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
        let now = Choice::RunsOn(id, its.runs_on.clone());
        let words = now.words(&self.hub.read(cx).index);
        let then =
            move |shell: &mut Self, from, to, window: &mut Window, cx: &mut Context<Self>| {
                if let (Choice::RunsOn(_, from), Choice::RunsOn(_, runs_on)) = (from, to) {
                    shell.change_where(id, from, runs_on, window, cx);
                }
            };
        self.select_from(key, "Runs on", words, now, then, cx)
    }

    fn change_where(
        &mut self,
        id: ExtensionId,
        from: RunsOn,
        runs_on: RunsOn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut listed = self.listed_extensions(cx).into_iter();
        let name = listed.find(|it| it.id == id.as_str()).map(|it| it.name);
        let asks = format!("Turn off {} there?", name.unwrap_or_default());
        let change = Change::RunExtensionOn {
            extension: id.to_string(),
            from,
            runs_on,
        };
        self.change_agents(change, asks, window, cx);
    }

    pub(super) fn rows_that_wait(
        &self,
        id: ExtensionId,
        its: &Where,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let is_a_page = height == ON_A_PAGE;
        its.wait_for_you()
            .map(|device| {
                let mut device = device.clone();
                if device.does == Does::SetUp && !is_a_page {
                    device.does = Does::Nothing;
                }
                self.where_row(id, &device, height, cx)
            })
            .collect()
    }

    fn where_row(
        &self,
        id: ExtensionId,
        device: &Device,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let index = &self.hub.read(cx).index;
        let icon = device_icon(index, device.id, System::of(index, device.id));
        let key = |what: &str| SharedString::from(format!("{what}-{}", device.id));
        let whose = div()
            .flex_1()
            .min_w(SHORTEST_NAME)
            .flex()
            .items_center()
            .gap(px(10.))
            .child(ui::icon(icon).size(ICON).text_color(look.quiet))
            .child(div().min_w_0().truncate().child(device.name.clone()));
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
            .children(self.what_it_does(id, device, cx).map(|action| {
                let place = div().flex().flex_none().justify_end().w(ACTION);
                place.child(action)
            }))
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
                    shell.set_up_extension(id, window, cx);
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
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.check_extension(id, on, window, cx);
                    }))
                    .into_any_element()
            }
        })
    }
}
