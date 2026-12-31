use super::{runs_on::ON_A_PAGE, why_not};
use crate::{
    icon_tiles,
    question::{side_by_side, source_link},
    shell::{At, Shell},
    theme::look,
    ui::{
        self, Weight,
        rows::{Head, Row, group, needs_you, section_of},
        sentence,
    },
};
use gpui_kit::*;
use meh_client::connectors;
use meh_link::api::{
    background_jobs::{self, JobKey},
    exports::GoesTo,
    extensions::{
        ChooseServer, TurnOption,
        view_model::{Button, ChosenServer, ExtensionPageView, Gets, Tone},
    },
    permissions::Line,
};
use meh_proto::extension::ExtensionId;

impl Shell {
    pub fn render_extension_page(
        &mut self,
        id: ExtensionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let shown = self.page_of_extension(id);
        let list = self.extensions();
        let listed = list.here().and_then(|all| all.row(id.as_str()));
        let page = shown.here();
        let known = page.map(|its| (&its.name, &its.icon, its.is_experimental));
        let listed = listed.map(|its| (&its.name, &its.icon, its.is_experimental));
        let why = why_not(&shown, cx);
        let Some((name, icon, is_experimental)) = known.or(listed) else {
            return why.into_iter().collect();
        };
        let head = Head::new(name.clone())
            .lead(icon_tiles::tile(icon, icon_tiles::ON_ITS_OWN, cx))
            .beside(is_experimental.then(|| ui::experimental(cx)))
            .below(self.at, &cx.weak_entity(), cx);
        let Some(page) = page else {
            return [head.render()].into_iter().chain(why).collect();
        };
        let head = match page.about.clone() {
            Some(about) => head.about(ui::quiet(about, cx)),
            None => head,
        };
        let head = head.action(self.what_you_can_do(id, page, cx));
        let mut content = vec![head.render()];
        for button in &page.buttons {
            if let Some(notice) = &button.notice
                && let Some(action) = self.drawn_button(button, id.as_str(), Weight::Plain, cx)
            {
                let row = Row::new(notice.words.clone())
                    .lead(needs_you(cx))
                    .control(action);
                content.push(group([row.render(cx)]));
            }
        }
        let index = &self.hub.read(cx).index;
        let its = connectors::row_of(index, id.into());
        let about = index.state.about(id.as_str());
        if let Some(its) = its
            .as_ref()
            .filter(|_| about.is_some_and(|it| it.account.is_some()))
        {
            let rows = self.way_in_rows(its, cx).into_iter();
            let also = page.also_used_at.clone();
            let also = also.map(|hosts| Row::new("Also used at").detail(hosts).render(cx));
            content.push(group(rows.chain(also)));
        }
        if let Some(server) = &page.server {
            let row = self.server_row(id, server, window, cx);
            content.push(group([row]));
        }
        content.extend(self.where_and_by_whom(id, page, cx));
        content.extend(self.options_of(id, page, cx));
        content.extend(self.profiles_of(id, cx));
        content.extend(self.render_its_view(id, window, cx));
        content.extend(self.where_threads_go(id, cx));
        content.extend(self.opens_its_page(id, cx));
        if let Some(its) = &its {
            content.extend(self.how_it_goes(its, cx));
            let gets = page.gets.iter().enumerate();
            let gets: Vec<_> = gets
                .map(|(at, it)| self.what_agents_get(at, it, cx))
                .collect();
            content.extend((!gets.is_empty()).then(|| group(gets)));
        }
        if let Some(may) = &page.may {
            let does = side_by_side(&page.brings, may, page.runs.as_deref(), cx);
            content.push(section_of("What it does", div(), does));
        }
        if let Some(its) = &its {
            content.extend(self.what_it_brings(its, cx));
        }
        if let Some(source) = &page.source {
            content.push(group([source_link(source, true, cx)]));
        }
        if let Some(why) = page.trouble.clone() {
            content.push(group([Row::new(why).lead(needs_you(cx)).render(cx)]));
        }
        content.extend(why);
        content
    }

    fn what_you_can_do(
        &self,
        id: ExtensionId,
        page: &ExtensionPageView,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = id.as_str();
        let drawn = |it: &Button, cx: &mut Context<Self>| {
            if self.fields.extensions.is_updating(it.does.adds()) {
                return Some(ui::busy("Updating", cx));
            }
            let button = self.drawn_button(it, id, Weight::Plain, cx)?;
            Some(button.into_any_element())
        };
        let buttons = page
            .buttons
            .iter()
            .filter(|it| it.notice.is_none())
            .filter_map(|it| drawn(it, cx));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(32.))
            .children(buttons)
    }

    fn where_and_by_whom(
        &self,
        id: ExtensionId,
        page: &ExtensionPageView,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut rows = vec![];
        let agent = page.agent.as_ref();
        if let Some((agent, needs)) = agent.and_then(|its| Some((its, its.needs.as_ref()?))) {
            let words = format!("Add a {}", agent.pays_with);
            let add = ui::button("add-what-it-needs", words, Weight::Plain, cx).on_click(
                cx.listener(move |shell, _, window, cx| shell.set_up_agent(id, false, window, cx)),
            );
            let dot = (needs.tone == Tone::NeedsYou).then(|| needs_you(cx));
            let row = Row::new(needs.words.clone()).show_some(dot);
            rows.push(row.control(add).render(cx));
        }
        if let Some(its) = &page.runs_on {
            let select = self.select_where(id, its, "runs-on", cx);
            let why_nowhere = its.why_nowhere.clone().unwrap_or_default();
            let installs = agent.and_then(|its| its.installs.as_ref());
            let installs = installs.filter(|its| its.tone == Tone::Working);
            let installs = installs.map(|its| self.says_how_it_installs(its, cx));
            let row = Row::new("Runs on")
                .state(why_nowhere, cx)
                .show_some(installs);
            rows.push(row.control(select).render(cx));
            rows.extend(self.rows_that_wait(its, ON_A_PAGE, cx));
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

    fn server_row(
        &mut self,
        id: ExtensionId,
        server: &ChosenServer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let refused = self.fields.extensions.refused_server.as_ref();
        let refused = refused.filter(|(its, _)| *its == id);
        let refused = refused.map(|(_, why)| sentence(why));
        let about = match (server.host == server.usual, server.signs_in) {
            (true, true) => {
                "Or the address of your own. You sign in again when it changes.".to_owned()
            }
            (true, false) => "Or the address of your own.".to_owned(),
            (false, _) => format!("Clear it to use {} again.", server.usual),
        };
        let row = Row::new("Server")
            .refused(refused.is_some())
            .detail(refused.clone().unwrap_or(about));
        let key = format!("server-of-{id}");
        let state = &self.hub.read(cx).index.state;
        let chooses = ChooseServer {
            extension: id,
            installation: state.installation(id.as_str()),
            instead_of: Some(server.host.clone()),
            host: None,
        };
        let save =
            move |shell: &mut Self, typed: String, window: &mut Window, cx: &mut Context<Self>| {
                let host = (!typed.is_empty()).then_some(typed);
                let chooses = chooses.clone();
                shell.chooses_server(ChooseServer { host, ..chooses }, window, cx);
            };
        let usual = server.usual.clone();
        let field = self.saved_field(&key, &server.host, usual, save, window, cx);
        let note = refused.is_none().then_some(key.as_str());
        self.field_row(row, note, field, window, cx).render(cx)
    }

    fn chooses_server(&mut self, chooses: ChooseServer, window: &Window, cx: &mut Context<Self>) {
        self.fields.extensions.refused_server = None;
        let extension = chooses.extension;
        self.does_then(chooses, window, cx, move |shell, answer, _, _| {
            if let Some(Err(why)) = answer {
                shell.fields.extensions.refused_server = Some((extension, why.words()));
            }
            Ok(())
        });
    }

    fn options_of(
        &self,
        id: ExtensionId,
        page: &ExtensionPageView,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = &self.hub.read(cx).index.state;
        let rows = page.options.iter().map(|it| {
            let on = state.has_option_on(id.as_str(), &it.option);
            let turn = TurnOption {
                extension: id,
                option: it.option.clone(),
                on: !on,
            };
            let switch = ui::switch(it.option.clone(), it.name.clone(), on, cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.change(turn.clone(), cx)));
            let row = Row::new(it.name.clone()).detail(it.about.clone());
            row.control(switch).render(cx)
        });
        let rows: Vec<_> = rows.collect();
        (!rows.is_empty()).then(|| group(rows).into_any_element())
    }

    fn what_agents_get(&self, at: usize, it: &Gets, cx: &mut Context<Self>) -> Stateful<Div> {
        let Line {
            icon, words, more, ..
        } = it.line.clone();
        let row = Row::new(words)
            .lead(ui::icon(&icon).text_color(look(cx).quiet))
            .detail(more.unwrap_or_default())
            .state(it.says.clone(), cx);
        let button = it.button.as_ref();
        let of = format!("gets-{at}");
        let button = button.and_then(|its| self.drawn_button(its, &of, Weight::Plain, cx));
        row.show_some(button).render(cx)
    }

    fn opens_its_page(&self, id: ExtensionId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pages = self.pages(cx);
        let rows: Vec<_> = pages
            .all_of_account(id)
            .map(|page| {
                let page_id = page.page;
                let row_id = match page_id {
                    None => SharedString::from("its-page"),
                    Some(page_id) => SharedString::from(format!("its-page-{page_id}")),
                };
                Row::new(page.name.clone())
                    .icon(ui::known_icon(&page.icon), cx)
                    .detail("Across all your projects")
                    .opens(
                        row_id,
                        cx.listener(move |shell, _, window, cx| {
                            shell.go(At::PageOfAccount(id, page_id), window, cx);
                        }),
                    )
                    .render(cx)
            })
            .collect();
        (!rows.is_empty()).then(|| group(rows))
    }

    fn where_threads_go(&self, id: ExtensionId, cx: &App) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        let goes_to = index.state.threads_go_to()?;
        let is_its = matches!(goes_to, GoesTo::Extension { id: its, .. } if its == id);
        let doing = index
            .work
            .get(&JobKey::new(background_jobs::JobKind::Exports, ""));
        let why = doing.filter(|_| is_its)?.trouble.as_deref()?;
        let row = Row::new("Couldn't send your threads")
            .detail(sentence(why))
            .refused(true);
        Some(group([row.render(cx)]))
    }
}
