use super::{Columns, why_not};
use crate::{
    look::{button_ground, look},
    names::Named as _,
    over::Line,
    rows::{Head, Row, group, needs_you},
    setup::RepositoryFor,
    shell::{At, Shell},
    table::TableRow,
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_link::api::extensions::{
    RemoveRepository,
    shown::{Extensions, Repository, Tone},
};

impl Shell {
    pub(super) fn repositories_row(&self, all: &Extensions, cx: &mut Context<Self>) -> AnyElement {
        let summary = &all.repository_summary;
        let detail = if summary.words.is_empty() {
            all.repositories
                .iter()
                .map(|it| it.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            summary.words.clone()
        };
        let trouble = summary.tone == Tone::NeedsYou;
        let empty = all.repositories.is_empty();
        let label = if empty { "Add" } else { "Manage" };
        let button = ui::button("repositories", label, Weight::Plain, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                if empty {
                    shell.add_repository(RepositoryFor::Extensions, window, cx);
                } else {
                    shell.go(At::ExtensionRepositories, window, cx);
                }
            },
        ));
        let row = Row::new("Repositories")
            .in_brief()
            .detail(detail.clone())
            .loud(trouble)
            .beside(trouble.then(|| needs_you(cx)))
            .control(button)
            .render(cx)
            .tooltip(ui::tip(detail, &self.holes));
        group([row])
    }

    pub fn render_repositories(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shown = self.extensions();
        let mut head = Head::new("Repositories").below(self.at, &cx.weak_entity(), cx);
        let Some(all) = shown.here() else {
            return [head.render()]
                .into_iter()
                .chain(why_not(&shown, cx))
                .collect();
        };
        if all.can_add_repository {
            let add = ui::button("add-repository", "Add repository", Weight::Main, cx).on_click(
                cx.listener(|shell, _, window, cx| {
                    shell.add_repository(RepositoryFor::Extensions, window, cx)
                }),
            );
            head = head.action(self.check_extensions(cx)).action(add);
        }
        let columns = Columns::new(self.room_on_a_page(window));
        let mut content = vec![head.render()];
        if all.repositories.is_empty() {
            content.push(ui::quiet(all.repository_summary.words.clone(), cx).into_any_element());
        } else {
            let rows = all
                .repositories
                .iter()
                .map(|it| self.repository_row(it, columns, cx));
            content.push(group(rows));
        }
        content.extend(why_not(&shown, cx));
        content
    }

    fn ask_to_remove_repository(
        &mut self,
        repository: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.extensions();
        let all = shown.here().into_iter().flat_map(|all| &all.repositories);
        let mut its = all.filter(|it| it.repository == repository);
        let remove = its.next().and_then(|it| it.remove.clone());
        if let Some(remove) = remove {
            self.press(remove, window, cx);
        }
    }

    fn repository_row(
        &self,
        it: &Repository,
        columns: Columns,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let key = SharedString::from(format!("more-{}", it.repository));
        let (url, repository) = (it.url.clone(), it.repository.clone());
        let removing = self.is_doing(
            |removes: &RemoveRepository| removes.repository == it.repository,
            cx,
        );
        let can_remove = it.remove.is_some() && !removing;
        let more = ui::more(key.clone(), &self.spots, &self.holes, cx)
            .named(format!("More for {}", it.name))
            .bg(button_ground(&look(cx)))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu(key.clone());
                let url = url.clone();
                let open = Line::new("Open on GitHub", move |_, _, cx| cx.open_url(&url));
                let mut items = vec![open];
                if can_remove {
                    let repository = repository.clone();
                    items.push(Line {
                        danger: true,
                        ..Line::new("Remove…", move |shell, window, cx| {
                            shell.ask_to_remove_repository(&repository, window, cx)
                        })
                    });
                }
                shell.show_menu(at, items, window, cx);
            }));
        let says = it.says.as_ref();
        let mark = match says.map(|it| it.tone) {
            _ if removing => Some(ui::spinner(&look(cx))),
            Some(Tone::NeedsYou | Tone::Failed) => Some(needs_you(cx).into_any_element()),
            Some(Tone::Working) => Some(ui::spinner(&look(cx))),
            _ => None,
        };
        let details = columns
            .details(false)
            .child(self.detail_cell(&it.repository, &it.about, says, cx))
            .children(mark)
            .child(more);
        let row = TableRow {
            id: SharedString::from(format!("repository-{}", it.repository)),
            name: it.name.clone(),
            icon: ui::icon("folder-git-2").text_color(look(cx).quiet),
            beside: vec![],
            cells: vec![details.into_any_element()],
            chevron: None,
            is_nested: false,
            is_faint: false,
        };
        columns.table.row(row, &self.holes, cx)
    }
}
