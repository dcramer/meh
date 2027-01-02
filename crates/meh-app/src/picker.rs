use crate::{
    overlays::{Kind, Line, Sits},
    shell::Shell,
    ui,
};
use gpui_kit::*;
use meh_client::{
    picker::{self, Choice, Picker},
    project_icon,
};
use meh_link::api::extensions::view_model::DeviceSelectionView;
use meh_proto::extension::ExtensionId;
use std::rc::Rc;

pub const WIDTH: Pixels = px(300.);

type Chosen = Rc<dyn Fn(&mut Shell, Choice, Choice, &mut Window, &mut Context<Shell>)>;

#[derive(Clone)]
pub struct Picking {
    pub at: Point<Pixels>,
    picker: Picker,
    is_long: bool,
    then: Chosen,
}

impl Picking {
    pub fn searches(&self) -> Option<String> {
        self.is_long.then(|| self.picker.searches().to_owned())
    }

    pub fn follows(&mut self, now: impl Fn(ExtensionId) -> Option<DeviceSelectionView>) {
        self.picker.follows(now);
    }

    pub fn closes(self, shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
        if let Some((from, to)) = self.picker.changed(&shell.hub.read(cx).index) {
            (self.then)(shell, from, to, window, cx);
        }
    }
}

impl Shell {
    pub fn show_picker(
        &mut self,
        at: Point<Pixels>,
        now: Choice,
        then: impl Fn(&mut Self, Choice, Choice, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picker = Picker::new(now);
        let picking = Picking {
            at,
            is_long: picker.is_long(&self.hub.read(cx).index),
            picker,
            then: Rc::new(then),
        };
        self.show_list(Kind::Picker(Box::new(picking)), window, cx);
    }

    pub fn select_from(
        &self,
        key: &'static str,
        label: &'static str,
        words: String,
        now: Choice,
        then: impl Fn(&mut Self, Choice, Choice, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let then: Chosen = Rc::new(then);
        ui::select(key, None, words.clone(), &self.spots, cx)
            .aria_label(format!("{label}: {words}"))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu(key);
                let then = then.clone();
                shell.show_picker(
                    at,
                    now.clone(),
                    move |shell, from, to, window, cx| then(shell, from, to, window, cx),
                    window,
                    cx,
                );
            }))
    }

    pub fn picker_lines(&self, its: &Picking, is_searching: bool, cx: &App) -> Vec<Line> {
        let index = &self.hub.read(cx).index;
        let icons = project_icon::all(&index.state.projects);
        let lines = its.picker.lines(index, is_searching);
        let line = |line: picker::Line| {
            let pick = line.pick;
            let project_icon = match pick {
                picker::Pick::Project(id) => icons.get(&id).cloned(),
                _ => None,
            };
            Line {
                icon: project_icon.is_none().then_some(line.icon),
                project_icon,
                right: line.says,
                off: !line.could_be_on,
                ticks: Some(line.is_on),
                ..Line::new(line.name, move |shell, _, cx| shell.flip(&pick, cx))
            }
        };
        let all = lines.all.map(|all| line(all).sits(Sits::First));
        let mut drawn: Vec<_> = all.into_iter().collect();
        if !drawn.is_empty() {
            drawn.push(Line::default());
        }
        drawn.extend(lines.each.into_iter().map(line));
        if !lines.together.is_empty() {
            drawn.push(Line::heading(lines.heading));
            drawn.extend(lines.together.into_iter().map(line));
        }
        drawn
    }

    fn flip(&mut self, pick: &picker::Pick, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        if let Some(its) = self.over.as_mut().and_then(|over| over.picking()) {
            its.picker.flip(index, pick);
        }
        cx.notify();
    }
}
