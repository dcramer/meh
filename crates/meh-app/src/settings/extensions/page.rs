use super::runs_on::ON_A_PAGE;
use crate::{
    emblem,
    look::look,
    names::Named as _,
    over::then,
    panel::{Permissions, Wants},
    rows::{Head, Row, group, section_of},
    shell::{At, Shell},
    ui::{self, Weight, sentence},
};
use gpui_kit::*;
use meh_client::{
    connectors::{self, Row as Service},
    extensions::{self, Kind},
    servers, words,
};
use meh_link::{
    api::{
        exports::GoesTo,
        settings::Change,
        work::{self, Key},
    },
    shared::Whose,
};
use meh_proto::extension::{Account, ExtensionId};

impl Shell {
    pub fn render_extension_page(
        &mut self,
        id: ExtensionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut listed = self.listed_extensions(cx).into_iter();
        let Some(listed) = listed.find(|listed| listed.id == id.as_str()) else {
            return vec![];
        };
        let index = &self.hub.read(cx).index;
        let its = connectors::row_of(index, id.into());
        let account = index.state.extensions.get(id.as_str());
        let account = account.and_then(|kept| kept.account());
        let site = account.as_ref().map(|its| its.signs_in_at().to_owned());
        let site = site.or_else(|| its.as_ref()?.host.clone());

        let head = Head::new(listed.name.clone())
            .lead(emblem::tile(&listed.icon, emblem::ON_ITS_OWN, cx))
            .beside(listed.is_experimental.then(|| ui::experimental(cx)))
            .below(self.at, &cx.weak_entity(), cx);
        let head = match site {
            Some(site) => head.about(ui::quiet(site, cx)),
            None if matches!(listed.kind, Kind::Agent | Kind::Provider) => {
                head.about(ui::quiet(listed.about.clone(), cx))
            }
            None => head,
        };
        let head = head.action(self.what_you_can_do(id, &listed.name, cx));
        let mut content = vec![head.render()];
        if let Some(why) = self.why_it_stands_idle(&listed.stands, cx) {
            content.push(group([Row::new(why).refused(true).render(cx)]));
        }
        if let (Some(account), Some(its)) = (account, &its) {
            let rows = self.way_in_rows(its, cx).into_iter();
            content.push(group(rows.chain(used_at(&account, cx))));
        }
        content.extend(self.where_and_by_whom(id, cx));
        content.extend(self.profiles_of(id, cx));
        content.extend(self.render_its_view(id, window, cx));
        content.extend(self.where_threads_go(id, cx));
        content.extend(self.opens_its_page(id, cx));
        if let Some(its) = &its {
            content.extend(self.how_it_goes(its, cx));
            let last = self.what_agents_get(id, its, cx);
            content.extend((!last.is_empty()).then(|| group(last)));
        }
        let state = &self.hub.read(cx).index.state;
        let kept = state.extensions.get(id.as_str());
        if let Some(wants) = kept.and_then(|kept| Wants::of_kept(id.as_str(), kept)) {
            let does = Permissions::of(state, wants).side_by_side(cx);
            content.push(section_of("What it does", div(), does));
        }
        if let Some(its) = &its {
            content.extend(self.row_to_skills(id.into(), cx));
            content.extend(self.what_it_brings(its, cx));
        }
        content
    }

    fn what_you_can_do(&self, id: ExtensionId, name: &str, cx: &mut Context<Self>) -> Div {
        let title = format!("Remove {name}?");
        let remove = ui::button("remove", "Remove", Weight::Plain, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                let index = &shell.hub.read(cx).index;
                let does = extensions::what_removing_does(index, id, meh_client::now_ms());
                let remove = then(move |shell: &mut Self, _, cx| {
                    let extension = id.to_string();
                    shell.change(Change::RemoveExtension { extension }, cx);
                });
                shell.confirm_removal(title.clone(), does, vec![], "Remove", remove, window, cx);
            },
        ));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(32.))
            .children(self.take_update_button(id.as_str(), cx))
            .child(remove)
    }

    fn where_and_by_whom(&self, id: ExtensionId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mut rows = vec![];
        if let Some(its) = self.where_it_runs(id, cx) {
            let select = self.select_where(id, &its, "runs-on", cx);
            let why_nowhere = its.why_nowhere.clone().unwrap_or_default();
            let row = Row::new("Runs on").state(why_nowhere, cx);
            rows.push(row.control(select).render(cx));
            rows.extend(self.rows_that_wait(id, &its, ON_A_PAGE, cx));
        }
        rows.extend(self.used_in_row(id.into(), cx));
        if rows.is_empty() {
            return None;
        }
        let trouble = self.fields.extensions.trouble.clone();
        let trouble = trouble.map(|why| ui::quiet(format!("{why}."), cx));
        let rows = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(group(rows))
            .children(trouble);
        Some(rows.into_any_element())
    }

    fn what_agents_get(
        &self,
        id: ExtensionId,
        it: &Service,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let index = &self.hub.read(cx).index;
        let Some(kept) = index.state.extensions.get(id.as_str()) else {
            return vec![];
        };
        let whose = Whose::from(id);
        let server = kept.service.as_ref();
        let server = server.map(|its| which_server(it, &its.name));
        let where_it_is = connectors::for_agents(index, id, it);
        let commands = kept.commands().into_keys();
        let commands: Vec<_> = commands
            .map(|name| {
                let where_it_is = extensions::where_its_command_is(index, id, &name, it);
                let about = extensions::about_command(index, id, &name);
                (about, where_it_is, name)
            })
            .collect();
        let also = connectors::state(index, whose).map(|its| its.also.clone());
        let also = also.unwrap_or_default().into_iter();
        let also: Vec<_> = also
            .filter_map(|id| {
                let connector = index.state.connectors.get(&id)?;
                let limited_to = connectors::limited_to(&index.state, &connector.used_in);
                Some((id, connector.name.clone(), limited_to.unwrap_or_default()))
            })
            .collect();
        let tools = server.map(|server| {
            Row::new("Tools for your agents")
                .icon("wrench", cx)
                .detail(server)
                .state(where_it_is, cx)
                .show_some(it.problem_everywhere.is_some().then(|| {
                    let icon = ui::icon("refresh-cw").text_color(look(cx).quiet);
                    ui::icon_button_with(icon, "check-again", "Check again", &self.holes, cx)
                        .on_click(cx.listener(move |shell, _, _, cx| shell.check_again(whose, cx)))
                }))
                .render(cx)
        });
        let commands = commands.into_iter().map(|(about, where_it_is, name)| {
            Row::new(format!("The {name} command"))
                .icon("terminal", cx)
                .detail(about)
                .state(where_it_is, cx)
                .render(cx)
        });
        let commands: Vec<_> = commands.collect();
        let also = also.into_iter().map(|(id, name, limited_to)| {
            let remove = ui::button(
                SharedString::from(format!("remove-{id}")),
                "Remove",
                Weight::Plain,
                cx,
            )
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.confirm_removing_connector(id, window, cx);
            }))
            .named(format!("Remove the connector {name}"));
            Row::new(format!("You also have a {name} connector"))
                .icon("plug", cx)
                .detail(limited_to)
                .control(remove)
                .render(cx)
        });
        tools.into_iter().chain(commands).chain(also).collect()
    }

    fn opens_its_page(&self, id: ExtensionId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pages = self.pages(cx);
        let page = pages.of_account(id)?;
        let row = Row::new(page.name.clone())
            .icon(page.icon, cx)
            .detail("Across all your projects")
            .opens(
                "its-page",
                cx.listener(move |shell, _, window, cx| {
                    shell.go(At::PageOfAccount(id), window, cx);
                }),
            );
        Some(group([row.render(cx)]))
    }

    fn where_threads_go(&self, id: ExtensionId, cx: &App) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        let goes_to = index.state.threads_go_to()?;
        let is_its = matches!(goes_to, GoesTo::Extension { id: its, .. } if its == id);
        let doing = index.work.get(&Key::new(work::Kind::Exports, ""));
        let why = doing.filter(|_| is_its)?.trouble.as_deref()?;
        let row = Row::new("Couldn't send your threads")
            .detail(sentence(why))
            .refused(true);
        Some(group([row.render(cx)]))
    }
}

fn which_server(it: &Service, name: &str) -> String {
    let host = it.host.clone().unwrap_or_default();
    format!("The MCP server {}, at {host}", servers::quoted(name))
}

fn used_at(account: &Account, cx: &App) -> Option<Stateful<Div>> {
    let hosts: Vec<_> = account.also_used_at().map(str::to_owned).collect();
    let row = Row::new("Also used at").detail(words::all(&hosts));
    (!hosts.is_empty()).then(|| row.render(cx))
}
