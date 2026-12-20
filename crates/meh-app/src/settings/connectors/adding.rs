use super::found::is_match;
use crate::{
    rows::{Head, group, section_of},
    settings::search::Search,
    shell::{At, Shell},
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_client::connectors::{self, Shown};
use meh_link::shared::Project;
use meh_proto::id::ProjectId;

pub const SEARCH: &str = "adding connectors";
const TITLE: &str = "Add connector";

impl Shell {
    pub fn render_connectors_of(
        &mut self,
        project: ProjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut its = connectors::rows_of(&self.hub.read(cx).index, project);
        let has_none = its.is_empty();
        let search = self.search_for(
            "a project's connectors",
            "Search its connectors",
            its.len(),
            window,
            cx,
        );
        its.retain(|(it, who)| search.finds(&it.name, &[Some(&*it.address), Some(&**who)]));
        let add =
            ui::button("add-connector", TITLE, Weight::Plain, cx).on_click(cx.listener(
                move |shell, _, window, cx| shell.go(At::AddConnector(project), window, cx),
            ));
        let rows = its.into_iter();
        let rows = rows.map(|(it, who)| self.connector_line_of_a_project(it, who, window, cx));
        let rows: Vec<_> = rows.collect();
        let list = match rows.is_empty() {
            true if has_none => ui::quiet("Its agents have no connectors.", cx)
                .text_size(ui::CONTROL)
                .into_any_element(),
            true => Search::nothing(cx),
            false => group(rows),
        };
        let content = div().flex().flex_col().gap(px(12.));
        section_of(
            "Connectors",
            add,
            content.children(search.field).child(list),
        )
    }

    pub fn render_add_connector_for(
        &mut self,
        id: ProjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let projects = &self.hub.read(cx).index.state.projects;
        let Some(Project { name, .. }) = projects.get(&id).cloned() else {
            return vec![];
        };
        let shown = self.shown_connectors(cx);
        let cover = self.cover(&shown, window, cx);
        let Shown {
            yours,
            github,
            mut offers,
            mut found,
        } = shown;
        if let Some(offer) = github.takes_a_token.filter(|_| github.is_yours) {
            offers.insert(0, offer);
        }
        found.splice(0..0, github.offers);
        let has_none = offers.is_empty() && found.is_empty();
        let count = offers.len() + found.len();
        let search = self.search_for(SEARCH, "Search connectors", count, window, cx);
        offers.retain(|it| is_match(&search, it));
        found.retain(|it| is_match(&search, it));
        let about = format!("What you add here is only for {name}.");
        let shell = cx.weak_entity();
        let head = Head::new(TITLE)
            .below(self.at, &shell, cx)
            .within(&name, At::Project(id), &shell, cx)
            .about(ui::quiet(about, cx).text_size(ui::CONTROL))
            .action(self.add_your_own(cx));
        let mut content = vec![head.render()];
        content.extend(search.field);
        let added = yours.into_iter().chain(github.tools);
        let added = added.filter(|it| self.is_new(it.id));
        let added = added.map(|it| self.render_connector_line(it, window, cx));
        let added: Vec<_> = added.collect();
        if !added.is_empty() {
            content.push(group(added));
        }
        if !has_none && offers.is_empty() && found.is_empty() {
            content.push(Search::nothing(cx));
        }
        if !offers.is_empty() {
            let columns = self.columns(window);
            content.push(self.render_cells(offers, columns, window, cx));
        }
        if !found.is_empty() {
            content.push(self.render_found_matches(found, window, cx));
        }
        content.extend(cover);
        content
    }
}
