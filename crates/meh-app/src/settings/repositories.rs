use super::extensions::why_not;
use crate::{
    overlays::Line,
    setup::{Setup, Step},
    shell::{At, Shell},
    theme::{button_ground, look},
    ui::{
        self, Weight,
        dialog::{self, DialogFrame, DialogSize, Header},
        rows::{Row, divider, needs_you},
    },
    ui_inspector::{self, Named as _},
};
use gpui_kit::{component::input::InputState, prelude::FluentBuilder as _, *};
use meh_client::{filter_threshold::is_many, formatting::count, sidebar::Page, skills};
use meh_link::{
    api::{
        Scope,
        extensions::{
            AddRepository, RemoveRepository,
            view_model::{ExtensionsView, Repository, Tone},
        },
    },
    shared::SkillOrigin,
};
use meh_proto::skills::repository_of;

const FIELD: &str = "Repository on GitHub";
const LIKE: &str = "Repository on GitHub, such as acme/tools";
const FIND_OR_ADD: &str = "Find one, or add one from GitHub such as acme/tools";
const ROW_SIDES: Pixels = px(16.);

fn is_match(it: &Repository, typed: &str) -> bool {
    let typed = repository_of(typed).unwrap_or_else(|| typed.to_lowercase());
    let mut names = [&it.name, &it.repository].into_iter();
    names.any(|name| name.to_lowercase().contains(&typed))
}

fn is_to_add(all: &[Repository], typed: &str) -> bool {
    repository_of(typed).is_some_and(|typed| {
        let mut listed = all.iter().filter(|it| it.repository == typed);
        listed.all(|it| it.says.is_some())
    })
}

impl Shell {
    pub(super) fn repositories_button(
        &self,
        when_empty: Weight,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let shown = self.extensions();
        let all = shown.here();
        if all.is_some_and(|all| !all.can_add_repository && all.repositories.is_empty()) {
            return None;
        }
        let hub = self.hub.read(cx);
        let is_empty = match all {
            Some(all) => all.repositories.is_empty(),
            None => hub.index.state.skills.is_empty(),
        };
        if is_empty && !hub.may(Scope::Admin) {
            return None;
        }
        let (words, weight) = match is_empty {
            true => ("Add repository", when_empty),
            false => ("Repositories", Weight::Plain),
        };
        let trouble = all.map(|all| &all.repository_summary);
        let trouble = trouble.filter(|summary| summary.tone == Tone::NeedsYou);
        let button = ui::button("repositories", words, weight, cx)
            .when_some(trouble, |button, summary| {
                button
                    .gap(px(7.))
                    .child(needs_you(cx))
                    .tooltip(ui::tip(summary.words.clone(), &self.holes))
            })
            .on_click(cx.listener(|shell, _, window, cx| shell.show_repositories(window, cx)));
        Some(button)
    }

    fn show_repositories(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.extensions();
        let filters = shown
            .here()
            .is_some_and(|all| is_many(all.repositories.len()));
        let like = if filters { FIND_OR_ADD } else { LIKE };
        let setup = Setup::new(Step::Repositories { filters }, like, window, cx);
        setup.field.update(cx, |field, cx| field.focus(window, cx));
        (self.setup, self.over) = (Some(setup), None);
        cx.notify();
    }

    pub fn render_repositories(
        &self,
        setup: &Setup,
        filters: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shown = self.extensions();
        let all = shown.here();
        let typed = setup.field.read(cx).value().trim().to_owned();
        let can_add = all.is_some_and(|all| all.can_add_repository);
        let is_ready = match all {
            Some(all) if filters => is_to_add(&all.repositories, &typed),
            _ => !typed.is_empty(),
        };
        let add = can_add.then(|| {
            let field = ui::input(&setup.field).aria_label(FIELD);
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(ui_inspector::field(FIELD, field).flex_1().min_w_0())
                .child(self.next_button("Add", is_ready, cx))
        });
        let rows = match all {
            Some(all) => self.repository_rows(all, if filters { &typed } else { "" }, cx),
            None => why_not(&shown, cx).into_iter().collect(),
        };
        let trouble = setup.trouble.as_ref().map(|why| {
            div()
                .id("trouble")
                .role(Role::Alert)
                .flex()
                .gap(px(8.))
                .min_w_0()
                .items_center()
                .tooltip(ui::tip(why.clone(), &self.holes))
                .child(ui::icon("x").text_color(look(cx).failed))
                .child(div().min_w_0().truncate().child(why.clone()))
                .into_any_element()
        });
        let foot = self.foot(trouble, vec![], cx);
        let list = dialog::scrolls("repositories-list", px(0.), rows, &setup.scroll, cx);
        let header = Header::new(dialog::title("Repositories")).below(add);
        DialogFrame::new(
            "repositories-dialog",
            "Repositories",
            DialogSize::Steps,
            header,
        )
        .body([list.into_any_element()])
        .footer(Some(foot))
        .on_submit(cx.listener(|shell, _, window, cx| shell.submit_setup_dialog(window, cx)))
        .moves_window(&self.grip)
        .render(
            &self.focus,
            Some("repositories-dialog".into()),
            &self.holes,
            window,
            cx,
        )
    }

    fn repository_rows(
        &self,
        all: &ExtensionsView,
        typed: &str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let found = all.repositories.iter().filter(|it| is_match(it, typed));
        let rows = found.enumerate().map(|(at, it)| {
            let line = (at > 0).then(|| divider(&look(cx)));
            let row = self.repository_row(it, cx);
            div()
                .flex_none()
                .children(line)
                .child(div().mx(-ROW_SIDES).child(row))
                .into_any_element()
        });
        let rows: Vec<_> = rows.collect();
        if !rows.is_empty() {
            return rows;
        }
        let words = if all.repositories.is_empty() {
            "Skills and extensions from a repository are off until you turn them on."
        } else if repository_of(typed).is_some() {
            "No matches. Choose Add to fetch it from GitHub."
        } else {
            "No matches"
        };
        vec![ui::quiet(words, cx).into_any_element()]
    }

    pub fn repository_next(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.extensions();
        let is_new = shown
            .here()
            .is_none_or(|all| is_to_add(&all.repositories, typed));
        let Some(setup) = self.setup.as_mut().filter(|setup| !setup.waiting) else {
            return;
        };
        let filters = matches!(setup.step, Step::Repositories { filters: true });
        if typed.is_empty() || (filters && !is_new) {
            return;
        }
        let Some(repository) = repository_of(typed) else {
            setup.trouble = Some("That isn't a repository on GitHub.".into());
            return cx.notify();
        };
        (setup.waiting, setup.trouble) = (true, None);
        let (id, typed) = (setup.id, typed.to_owned());
        let adds = AddRepository {
            repository: repository.clone(),
        };
        self.does_then(adds, window, cx, move |shell, ended, window, cx| {
            let Some(setup) = shell.setup.as_mut().filter(|setup| setup.id == id) else {
                ended.transpose()?;
                return Ok(());
            };
            setup.waiting = false;
            match ended {
                Some(Ok(_)) if setup.field.read(cx).value().trim() != typed => {}
                Some(Ok(_)) => {
                    let now = if filters { repository } else { String::new() };
                    let set = |field: &mut InputState, cx: &mut Context<InputState>| {
                        field.set_value(now, window, cx);
                    };
                    setup.field.update(cx, set);
                }
                Some(Err(why)) => setup.trouble = Some(ui::sentence(&why.words())),
                None => {}
            }
            Ok(())
        });
    }

    pub(super) fn can_remove_repository(&self, repository: &str) -> bool {
        let shown = self.extensions();
        let mut all = shown.here().into_iter().flat_map(|all| &all.repositories);
        all.any(|it| it.repository == repository && it.remove.is_some())
    }

    pub(super) fn is_removing_repository(&self, repository: &str, cx: &App) -> bool {
        self.is_doing(
            |removes: &RemoveRepository| removes.repository == repository,
            cx,
        )
    }

    pub(super) fn ask_to_remove_repository(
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

    fn repository_row(&self, it: &Repository, cx: &mut Context<Self>) -> Stateful<Div> {
        let key = SharedString::from(format!("more-{}", it.repository));
        let (url, repository) = (it.url.clone(), it.repository.clone());
        let removing = self.is_removing_repository(&it.repository, cx);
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
        let tone = says.map(|it| it.tone);
        let is_loud = matches!(tone, Some(Tone::NeedsYou | Tone::Failed));
        let mark = match tone {
            _ if removing => Some(ui::spinner(&look(cx))),
            _ if is_loud => Some(needs_you(cx).into_any_element()),
            Some(Tone::Working) => Some(ui::spinner(&look(cx))),
            _ => None,
        };
        let brings = match says {
            Some(_) => vec![],
            None => self.links_to_what_it_brings(it, cx),
        };
        let row = Row::new(it.name.clone())
            .icon("folder-git-2", cx)
            .a_thing()
            .on_one_line();
        let row = match brings.is_empty() {
            true => row
                .detail(says.map_or(&it.about, |says| &says.words).clone())
                .loud(is_loud),
            false => {
                let line = div()
                    .flex()
                    .gap(px(12.))
                    .text_color(look(cx).quiet)
                    .line_height(relative(1.45));
                row.below([line.children(brings).into_any_element()])
            }
        };
        row.show_some(mark).control(more).render(cx)
    }

    fn links_to_what_it_brings(
        &self,
        it: &Repository,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let link = |words: String, cx: &App| {
            let name = format!("{words} from {}", it.name);
            let id = SharedString::from(name.clone());
            ui::text_link(div().id(id).child(words).named(name), &look(cx))
                .underline()
                .text_decoration_color(look(cx).faint)
        };
        let extensions = (it.extensions > 0).then(|| {
            let name = it.name.clone();
            link(count(it.extensions, "extension"), cx).on_click(cx.listener(
                move |shell, _, window, cx| {
                    shell.close_setup(window, cx);
                    shell.go(At::Settings(Page::Extensions), window, cx);
                    shell.search_extensions(&name, window, cx);
                },
            ))
        });
        let from = SkillOrigin::Repository(it.repository.clone());
        let source = skills::source(&self.hub.read(cx).index, &from);
        let skills = source.filter(|_| it.skills > 0).map(|source| {
            let mark = source.source_mark();
            link(count(it.skills, "skill"), cx).on_click(cx.listener(
                move |shell, _, window, cx| {
                    shell.close_setup(window, cx);
                    shell.go(At::Skills(mark), window, cx);
                },
            ))
        });
        extensions.into_iter().chain(skills).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::extensions::view_model::StatusBadge;
    use std::prelude::v1::test;

    #[test]
    fn one_is_found_by_part_of_its_name_or_its_address() {
        let it = Repository {
            name: "Acme/Tools".into(),
            repository: "acme/before".into(),
            ..Repository::default()
        };
        for typed in [
            "",
            "tool",
            "ACME/",
            "https://github.com/acme/tools",
            "Before",
        ] {
            assert!(is_match(&it, typed), "{typed}");
        }
        assert!(!is_match(&it, "acme/other"));
    }

    #[test]
    fn finding_one_thats_there_doesnt_add_it_again() {
        let it = Repository {
            repository: "acme/tools".into(),
            ..Repository::default()
        };
        let all = std::slice::from_ref(&it);
        for typed in ["", "tool", "Acme/Tools", "https://github.com/acme/tools"] {
            assert!(!is_to_add(all, typed), "{typed}");
        }
        assert!(is_to_add(all, "acme/other"));
        let unreadable = Repository {
            says: Some(StatusBadge::default()),
            ..it
        };
        assert!(is_to_add(&[unreadable], "acme/tools"));
    }
}
