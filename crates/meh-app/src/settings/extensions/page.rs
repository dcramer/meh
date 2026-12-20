use crate::{
    emblem,
    look::look,
    names::Named as _,
    rows::{Head, Row, group, needs_you},
    shell::Shell,
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_client::{
    connectors::{self, Row as Service},
    extensions, servers, words,
};
use meh_link::shared::Whose;
use meh_proto::extension::{Account, ExtensionId, is_own};

impl Shell {
    pub(super) fn settings_of(&self, id: &str, cx: &App) -> Option<ExtensionId> {
        let id = id.parse().ok()?;
        extensions::has_settings(&self.hub.read(cx).index.state, id).then_some(id)
    }

    pub(super) fn wants_its_account(&self, id: &str, cx: &App) -> Option<Div> {
        let id = self.settings_of(id, cx)?;
        let it = connectors::row_of(&self.hub.read(cx).index, id.into())?;
        let words = ui::quiet(it.wants_sign_in?, cx).flex_none();
        let has_expired = !it.was_never_signed_in && it.waits_for_you();
        let mark = has_expired.then(|| needs_you(cx));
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
        &self,
        id: ExtensionId,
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
        let server = kept.service.as_ref().map(|its| its.name.clone());
        let server = which_server(&it, &server.unwrap_or_default());
        let account = kept.account();
        let site = account.as_ref().map(|its| its.signs_in_at().to_owned());
        let site = site.or_else(|| it.host.clone()).unwrap_or_default();
        let where_it_is = connectors::for_agents(index, id, &it);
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
        let icon = listed.map_or_else(|| "puzzle".to_owned(), |its| its.icon);
        let head = Head::new(it.name.clone())
            .lead(emblem::tile(&icon, emblem::ON_ITS_OWN, cx))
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
        let tools = Row::new("Tools for your agents")
            .icon("wrench", cx)
            .detail(server)
            .state(where_it_is, cx)
            .show_some(it.problem_everywhere.is_some().then(|| {
                let icon = ui::icon("refresh-cw").text_color(look(cx).quiet);
                ui::icon_button_with(icon, "check-again", "Check again", &self.holes, cx)
                    .on_click(cx.listener(move |shell, _, _, cx| shell.check_again(whose, cx)))
            }));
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
        let also: Vec<_> = also.collect();
        let mut content = vec![head.render()];
        content.extend(account);
        content.extend(self.how_it_goes(&it, cx));
        content.push(group([tools.render(cx)].into_iter().chain(also)));
        content.extend(self.what_it_brings(&it, cx));
        content.extend(self.recent_calls(&it, cx));
        content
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
