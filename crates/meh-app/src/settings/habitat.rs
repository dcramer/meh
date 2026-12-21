use crate::{
    over::{Kind, Line},
    rows::Row,
    shell::Shell,
    ui,
};
use gpui_kit::*;
use meh_link::{
    api::settings::Change,
    habitat::{HabitatKind, is_on_github},
};
use meh_proto::id::ProjectId;

const AS_THE_REST: &str = "Same as the rest";

fn change(of: Option<ProjectId>, to: Option<HabitatKind>) -> Change {
    match of {
        Some(project) => Change::ProjectHabitat {
            project,
            habitat: to,
        },
        None => Change::Habitat {
            habitat: to.unwrap_or_default(),
        },
    }
}

impl Shell {
    fn picked_habitat(&self, of: Option<ProjectId>, cx: &App) -> Option<HabitatKind> {
        let state = &self.hub.read(cx).index.state;
        match of {
            Some(project) => state.projects.get(&project)?.habitat,
            None => Some(state.habitat),
        }
    }

    pub fn habitat_row(&self, of: Option<ProjectId>, cx: &mut Context<Self>) -> Stateful<Div> {
        let state = &self.hub.read(cx).index.state;
        let picked = self.picked_habitat(of, cx);
        let its =
            of.and_then(|project| Some((state.habitat_of(project), state.projects.get(&project)?)));
        let cant = its
            .is_some_and(|(kind, project)| kind == HabitatKind::Sandbox && !is_on_github(project));
        let detail = match (of, picked) {
            (Some(_), _) if cant => "It isn't on GitHub, which a sandbox needs.",
            (Some(_), _) => "",
            (None, Some(HabitatKind::Sandbox)) => {
                "Where new threads run. Chats stay in a worktree."
            }
            (None, _) => "Where new threads run.",
        };
        let words = picked.map_or(AS_THE_REST, HabitatKind::name);
        let is_experimental = picked.is_some_and(HabitatKind::is_experimental);
        let pick = ui::select("habitat", None, words, &self.spots, cx)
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

    pub fn habitat_lines(&self, of: Option<ProjectId>, cx: &App) -> Vec<Line> {
        let picked = self.picked_habitat(of, cx);
        let everywhere = self.hub.read(cx).index.state.habitat;
        let line = |to: Option<HabitatKind>, name: &str, detail: &str| Line {
            detail: detail.to_owned(),
            on: to == picked,
            is_experimental: to.is_some_and(HabitatKind::is_experimental),
            ..Line::new(name, move |shell, _, cx| shell.change(change(of, to), cx))
        };
        let as_the_rest = of.map(|_| line(None, AS_THE_REST, everywhere.name()));
        let kinds = HabitatKind::ALL.map(|kind| line(Some(kind), kind.name(), kind.about()));
        as_the_rest.into_iter().chain(kinds).collect()
    }
}
