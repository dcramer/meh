use crate::{
    setup::{RepositoryFor, Setup},
    shell::{At, Shell},
    ui::{self, field},
};
use gpui_kit::*;
use meh_link::{
    api::{
        extensions::AddRepository,
        settings::{Change, ChangeSettings},
    },
    shared::SkillOrigin,
};
use meh_proto::skills::repository_of;

impl Shell {
    pub(super) fn add_repository(
        &mut self,
        for_what: RepositoryFor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let setup = Setup::repository(for_what, window, cx);
        setup.field.update(cx, |field, cx| field.focus(window, cx));
        (self.setup, self.over) = (Some(setup), None);
        cx.notify();
    }

    pub fn render_add_repository(
        &self,
        for_what: RepositoryFor,
        setup: &Setup,
        cx: &mut Context<Self>,
    ) -> (String, Vec<AnyElement>) {
        let is_ready = !setup.field.read(cx).value().trim().is_empty();
        let mut content = vec![field("Repository on GitHub", &setup.field, cx)];
        let title = match for_what {
            RepositoryFor::Skills => {
                content.extend(self.group_of_new(cx));
                "Add skills"
            }
            RepositoryFor::Extensions => "Add repository",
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
                .child(ui::icon("x").text_color(crate::theme::look(cx).failed))
                .child(div().min_w_0().truncate().child(why.clone()))
                .into_any_element()
        });
        let add = self.next_button("Add", is_ready, cx);
        content.push(self.foot(trouble, vec![add], cx));
        (title.into(), content)
    }

    pub fn repository_next(
        &mut self,
        for_what: RepositoryFor,
        typed: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(setup) = &mut self.setup else { return };
        if typed.is_empty() {
            return;
        }
        let Some(repository) = repository_of(typed) else {
            setup.trouble = Some("That isn't a repository on GitHub.".into());
            return cx.notify();
        };
        if for_what == RepositoryFor::Extensions {
            setup.waiting = true;
            let field = setup.field.clone();
            return self.does_then(
                AddRepository { repository },
                window,
                cx,
                move |shell, ended, window, cx| {
                    let Some(setup) = shell.setup.as_mut().filter(|setup| setup.field == field)
                    else {
                        ended.transpose()?;
                        return Ok(());
                    };
                    setup.waiting = false;
                    match ended {
                        Some(Ok(_)) => shell.close_setup(window, cx),
                        Some(Err(why)) => setup.trouble = Some(ui::sentence(&why.words())),
                        None => {}
                    }
                    Ok(())
                },
            );
        }
        let group = setup.group.take();
        let mark = SkillOrigin::Repository(repository.clone()).as_mark();
        let is_listed = self
            .hub
            .read(cx)
            .index
            .state
            .skills
            .contains_key(&repository);
        if is_listed {
            setup.waiting = true;
            let field = setup.field.clone();
            return self.does_then(
                ChangeSettings {
                    changes: vec![Change::ConfirmSkills { repository, group }],
                },
                window,
                cx,
                move |shell, ended, window, cx| {
                    let Some(setup) = shell.setup.as_mut().filter(|setup| setup.field == field)
                    else {
                        ended.transpose()?;
                        return Ok(());
                    };
                    setup.waiting = false;
                    match ended {
                        Some(Ok(_)) => {
                            shell.close_setup(window, cx);
                            shell.go(At::Skills(mark), window, cx);
                        }
                        Some(Err(why)) => setup.trouble = Some(ui::sentence(&why.words())),
                        None => {}
                    }
                    Ok(())
                },
            );
        }
        self.close_setup(window, cx);
        self.change(vec![Change::AddSkills { repository, group }], cx);
        self.go(At::Skills(mark), window, cx);
    }
}
