use crate::{
    emblem,
    look::look,
    names::Named as _,
    rows::{Head, Row, group, needs_you},
    shell::{At, Shell},
    ui::{self, Weight, sentence},
};
use gpui_kit::*;
use meh_client::{
    connectors::{self, Row as Service},
    extensions, servers, words,
};
use meh_link::{
    api::{
        exports::GoesTo,
        work::{Key, Kind},
    },
    shared::Whose,
};
use meh_proto::extension::{Account, ExtensionId, is_own};

impl Shell {
    pub(super) fn settings_of(&self, id: &str, cx: &App) -> Option<ExtensionId> {
        let id = id.parse().ok()?;
        extensions::has_settings(&self.hub.read(cx).index.state, id).then_some(id)
    }

    pub(super) fn wants_its_account(&self, id: &str, cx: &App) -> Option<Div> {
        let id = self.settings_of(id, cx)?;
        let it = connectors::row_of(&self.hub.read(cx).index, id.into())?;
        let has_expired = !it.was_never_signed_in && it.waits_for_a_sign_in();
        let (words, is_waiting) = match (it.wants_sign_in, it.skills.changed()) {
            (Some(words), _) => (words.to_owned(), has_expired),
            (None, changed) => (changed?.words, true),
        };
        let words = ui::quiet(words, cx).flex_none();
        let mark = is_waiting.then(|| needs_you(cx));
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .children(mark)
                .child(words),
        )
    }

    pub fn render_extension_page(
        &mut self,
        id: ExtensionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let index = &self.hub.read(cx).index;
        let whose = Whose::from(id);
        let (kept, it) = (
            index.state.extensions.get(id.as_str()),
            connectors::row_of(index, whose),
        );
        let (Some(kept), Some(it)) = (kept, it) else {
            return vec![];
        };
        let server = kept.service.as_ref();
        let server = server.map(|its| which_server(&it, &its.name));
        let account = kept.account();
        let site = account.as_ref().map(|its| its.signs_in_at().to_owned());
        let site = site.or_else(|| it.host.clone()).unwrap_or_default();
        let where_it_is = connectors::for_agents(index, id, &it);
        let commands = kept.commands().into_keys();
        let commands: Vec<_> = commands
            .map(|name| {
                let where_it_is = extensions::where_its_command_is(index, id, &name, &it);
                (
                    extensions::about_command(index, id, &name),
                    where_it_is,
                    name,
                )
            })
            .collect();
        let also = connectors::state(index, whose).map(|its| its.also.clone());
        let also = also.unwrap_or_default().into_iter();
        let also: Vec<_> = also
            .filter_map(|id| {
                let connector = index.state.connectors.get(&id)?;
                let used_by = connectors::used_by(index, &connector.is_for);
                Some((id, connector.name.clone(), used_by))
            })
            .collect();

        let mut listed = self.listed_extensions(cx).into_iter();
        let listed = listed.find(|listed| listed.id == id.as_str());
        let is_experimental = listed.as_ref().is_some_and(|its| its.is_experimental);
        let icon = listed.map_or_else(|| "puzzle".to_owned(), |its| its.icon);
        let head = Head::new(it.name.clone())
            .lead(emblem::tile(&icon, emblem::ON_ITS_OWN, cx))
            .beside(is_experimental.then(|| ui::experimental(cx)))
            .about(ui::quiet(site, cx))
            .below(self.at, &cx.weak_entity(), cx);
        let head = match is_own(id.as_str()) {
            true => head.action(self.more_of_extension(id.to_string(), it.name.clone(), cx)),
            false => head,
        };
        let account = account.map(|account| {
            let rows = self.way_in_rows(&it, cx).into_iter();
            group(rows.chain(used_at(&account, cx)))
        });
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
        let also = also.into_iter().map(|(id, name, used_by)| {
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
                .detail(used_by)
                .control(remove)
                .render(cx)
        });
        let last: Vec<_> = tools.into_iter().chain(commands).chain(also).collect();
        let changed = self.what_changed(&it, cx);
        let skills = self.its_skills(&it, window, cx);
        let mut content = vec![head.render()];
        content.extend(changed);
        content.extend(account);
        content.extend(self.render_its_view(id, window, cx));
        content.extend(self.where_threads_go(id, cx));
        content.extend(self.opens_its_page(id, cx));
        content.extend(self.how_it_goes(&it, cx));
        content.extend((!last.is_empty()).then(|| group(last)));
        content.extend(skills);
        content.extend(self.what_it_brings(&it, cx));
        content.extend(self.recent_calls(&it, cx));
        content
    }
}

impl Shell {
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
        let row = match index.state.has_on(id.as_str()) {
            false => {
                let kept = index.state.destinations.get(&id)?;
                Row::new("Send your threads to")
                    .icon("send", cx)
                    .detail(kept.label.clone())
                    .state("Off", cx)
            }
            true => {
                let goes_to = index.state.threads_go_to()?;
                let is_its = matches!(goes_to, GoesTo::Extension { id: its, .. } if its == id);
                let doing = index.work.get(&Key::new(Kind::Exports, ""));
                let why = doing.filter(|_| is_its)?.trouble.as_deref()?;
                Row::new("Couldn't send your threads")
                    .detail(sentence(why))
                    .refused(true)
            }
        };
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
