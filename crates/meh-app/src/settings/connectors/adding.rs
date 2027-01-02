use super::discovered::is_match;
use crate::{
    shell::{At, Shell},
    ui::{
        self,
        rows::{Head, group, section, section_of},
    },
};
use gpui_kit::*;
use meh_client::connectors::{self, Shown};
use meh_link::shared::Project;
use meh_proto::id::ProjectId;

pub const SEARCH: &str = "adding connectors";
pub const TITLE: &str = "Add connector";

impl Shell {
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
            mut offers,
            mut found,
        } = shown;
        let mut others = connectors::not_in_a_project(&self.hub.read(cx).index, id);
        let has_none = offers.is_empty() && found.is_empty();
        let count = others.len() + offers.len() + found.len();
        let search = self.search_for(SEARCH, "Search connectors", count, window, cx);
        offers.retain(|it| is_match(&search, it));
        found.retain(|it| is_match(&search, it));
        others.retain(|it| search.finds(&it.name, &[Some(it.leads_to.as_str())]));
        let about = format!("New connectors you add here are only used in {name}.");
        let shell = cx.weak_entity();
        let head = Head::new(TITLE)
            .below(self.at, &shell, cx)
            .within(&name, At::Project(id), &shell, cx)
            .about(ui::quiet(about, cx))
            .action(self.add_your_own(cx));
        let mut content = vec![head.render()];
        content.extend(search.field);
        let added = yours.into_iter().filter(|it| self.is_new(it.id));
        let added = added.map(|it| self.render_connector_line(it, window, cx));
        let added: Vec<_> = added.collect();
        if !added.is_empty() {
            content.push(group(added));
        }
        let has_others = !others.is_empty();
        if has_others {
            let rows = others.into_iter();
            let rows = rows.map(|it| self.line_of_one_to_add(it, id, window, cx));
            content.push(section("Yours", rows.collect::<Vec<_>>()));
        }
        if has_none {
            content.extend(self.why_no_offers(cx));
        } else if !has_others && offers.is_empty() && found.is_empty() {
            content.push(ui::nothing_found(cx));
        }
        if !offers.is_empty() {
            let columns = self.columns(window);
            let offers = self.render_cells(offers, columns, window, cx);
            content.push(match has_others {
                true => section_of("Add more", div(), offers),
                false => offers,
            });
        }
        if !found.is_empty() {
            content.push(self.render_found_matches(found, window, cx));
        }
        content.extend(cover);
        content
    }
}
