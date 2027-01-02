use crate::{
    overlays::{Kind, Line},
    shell::Shell,
    ui::{self, rows::Row},
};
use gpui_kit::*;
use meh_link::{api::settings::Change, habitat::HabitatKind};
use meh_proto::id::{DeviceId, ProjectId};

const AS_THE_REST: &str = "Use default";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HabitatOf {
    Everything,
    Project(ProjectId),
    Device(DeviceId),
}

fn change(of: HabitatOf, habitat: Option<HabitatKind>) -> Change {
    match of {
        HabitatOf::Everything => Change::Habitat {
            habitat: habitat.unwrap_or_default(),
        },
        HabitatOf::Project(project) => Change::ProjectHabitat { project, habitat },
        HabitatOf::Device(device) => Change::DeviceHabitat { device, habitat },
    }
}

impl Shell {
    fn picked_habitat(&self, of: HabitatOf, cx: &App) -> Option<HabitatKind> {
        let state = &self.hub.read(cx).index.state;
        match of {
            HabitatOf::Everything => Some(state.habitat),
            HabitatOf::Project(project) => state.projects.get(&project)?.habitat,
            HabitatOf::Device(device) => state.devices.get(&device)?.habitat,
        }
    }

    fn lacks_what_a_sandbox_needs(&self, of: HabitatOf, cx: &App) -> bool {
        let HabitatOf::Project(id) = of else {
            return false;
        };
        let index = &self.hub.read(cx).index;
        let project = index.state.projects.get(&id);
        let is_in_one = |device| index.state.effective_habitat(id, device) == HabitatKind::Sandbox;
        project.is_some_and(|its| its.on_github().is_none())
            && index.workers.keys().copied().any(is_in_one)
    }

    pub fn habitat_row(&self, of: HabitatOf, cx: &mut Context<Self>) -> Stateful<Div> {
        let picked = self.picked_habitat(of, cx);
        let cant = self.lacks_what_a_sandbox_needs(of, cx);
        let detail = match (of, picked) {
            _ if cant => "This project isn't on GitHub, which sandboxes require.",
            (HabitatOf::Everything, Some(HabitatKind::Sandbox)) => {
                "Where new threads run. Chats stay in a worktree."
            }
            (HabitatOf::Everything, _) => "Where new threads run.",
            (HabitatOf::Project(_), _) => "Where new threads run",
            (HabitatOf::Device(_), _) => "",
        };
        let everywhere = self.hub.read(cx).index.state.habitat;
        let as_the_rest = || format!("{AS_THE_REST}: {}", everywhere.name());
        let words = picked.map_or_else(as_the_rest, |kind| kind.name().to_owned());
        let is_experimental = picked.is_some_and(HabitatKind::is_experimental);
        let pick = ui::select("habitat", None, words.clone(), &self.spots, cx)
            .aria_label(format!("Habitat: {words}"))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.show_list(Kind::Habitats(of), window, cx);
            }));
        Row::new("Habitat")
            .beside(is_experimental.then(|| ui::experimental(cx)))
            .detail(detail)
            .refused(cant)
            .control(pick)
            .render(cx)
    }

    pub fn habitat_lines(&self, of: HabitatOf, cx: &App) -> Vec<Line> {
        let picked = self.picked_habitat(of, cx);
        let everywhere = self.hub.read(cx).index.state.habitat;
        let line = |to: Option<HabitatKind>, name: &str, detail: &str| Line {
            detail: detail.to_owned(),
            on: to == picked,
            is_experimental: to.is_some_and(HabitatKind::is_experimental),
            ..Line::new(name, move |shell, _, cx| shell.change(change(of, to), cx))
        };
        let has_a_rest = of != HabitatOf::Everything;
        let as_the_rest = has_a_rest.then(|| line(None, AS_THE_REST, everywhere.name()));
        let kinds = HabitatKind::ALL.map(|kind| line(Some(kind), kind.name(), kind.description()));
        as_the_rest.into_iter().chain(kinds).collect()
    }
}
