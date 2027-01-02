use crate::{
    shell::Shell,
    theme::look,
    ui::{
        self, Weight,
        rows::{needs_you, panel},
    },
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    picker::Choice,
    system::{System, device_icon},
};
use meh_link::api::{
    extensions::{
        DeviceScope,
        view_model::{Button, DeviceSelectionView, OneDevice, StatusBadge, Tone},
    },
    settings::Change,
};
use meh_proto::extension::ExtensionId;

const LONGEST: Pixels = px(224.);
const SHORTEST_NAME: Pixels = px(110.);
const ICON: Pixels = px(15.);
const ACTION: Pixels = px(66.);
pub const ON_A_PAGE: Pixels = px(52.);
pub const IN_A_DIALOG: Pixels = px(46.);

fn mark(tone: Tone, cx: &App) -> Option<AnyElement> {
    match tone {
        Tone::NeedsYou => Some(needs_you(cx).into_any_element()),
        Tone::Working => Some(ui::spinner(&look(cx))),
        Tone::Note | Tone::Failed | Tone::Done => None,
    }
}

fn said(says: &StatusBadge, id: SharedString, holes: &ui::Holes, cx: &App) -> Stateful<Div> {
    let words = says.words.clone();
    div()
        .id(id)
        .flex()
        .min_w_0()
        .max_w(LONGEST)
        .items_center()
        .gap(px(7.))
        .children(mark(says.tone, cx))
        .child(
            ui::quiet(words.clone(), cx)
                .min_w_0()
                .line_height(px(18.))
                .line_clamp(2),
        )
        .tooltip(ui::tip(words, holes))
}

impl Shell {
    pub(super) fn select_where(
        &self,
        id: ExtensionId,
        its: &DeviceSelectionView,
        key: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let index = &self.hub.read(cx).index;
        let runs_on = index.state.runs_on(id.as_str()).clone();
        let now = Choice::RunsOn(id, Box::new(its.clone()), runs_on);
        let words = now.words(index);
        let then =
            move |shell: &mut Self, from, to, window: &mut Window, cx: &mut Context<Self>| {
                if let (Choice::RunsOn(_, _, from), Choice::RunsOn(_, _, runs_on)) = (from, to) {
                    shell.change_where(id, from, runs_on, window, cx);
                }
            };
        self.select_from(key, "Runs on", words, now, then, cx)
    }

    fn change_where(
        &mut self,
        id: ExtensionId,
        from: DeviceScope,
        runs_on: DeviceScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &self.hub.read(cx).index.state;
        let asks = format!(
            "Turn off {} on the other devices?",
            state.extension_name(id.as_str())
        );
        let change = Change::RunExtensionOn {
            extension: id.to_string(),
            from,
            runs_on,
        };
        self.change_agents(change, asks, window, cx);
    }

    pub(super) fn rows_that_wait(
        &self,
        its: &DeviceSelectionView,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let is_a_page = height == ON_A_PAGE;
        let waiting = its.wait_for_you();
        let rows = waiting.map(|device| {
            let button = device.button.as_ref();
            let button = button.filter(|its| is_a_page || !its.sets_up());
            self.where_row(device, button, height, cx)
        });
        rows.collect()
    }

    pub fn rows_that_run_it(
        &self,
        its: &DeviceSelectionView,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let rows = its.devices.iter().filter(|device| device.runs_there);
        let rows =
            rows.map(|device| self.where_row(device, device.button.as_ref(), IN_A_DIALOG, cx));
        rows.collect()
    }

    fn where_row(
        &self,
        device: &OneDevice,
        button: Option<&Button>,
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
        let action = button.and_then(|its| self.what_it_does(device, its, cx));
        panel()
            .id(key("row"))
            .flex_nowrap()
            .h(height)
            .py(px(0.))
            .gap(px(14.))
            .when(height == IN_A_DIALOG, |row| {
                row.flex_none().bg(transparent_black()).px(px(0.))
            })
            .child(whose)
            .children(says)
            .children(action.map(|action| {
                let place = div().flex().flex_none().justify_end().min_w(ACTION);
                place.child(action)
            }))
    }

    fn what_it_does(
        &self,
        device: &OneDevice,
        button: &Button,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if device.is_checking && button.checks() {
            let ring = div()
                .flex()
                .flex_none()
                .size(px(28.))
                .items_center()
                .justify_center()
                .child(ui::spinner(&look(cx)));
            return Some(ring.into_any_element());
        }
        let of = device.id.to_string();
        let drawn = self.drawn_button(button, &of, Weight::Plain, cx)?;
        Some(drawn.into_any_element())
    }
}
