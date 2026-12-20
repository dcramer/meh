use crate::{
    look::look,
    over::{Line, below},
    rows::Row,
    shell::{At, Shell},
    ui::{self, sentence},
};
use gpui_kit::*;
use meh_client::{connectors, skills};
use meh_link::{
    api::settings::{self, Change},
    place,
    shared::{For, State},
};
use meh_proto::id::{ConnectorId, DeviceId, ProfileId, ProjectId};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grouped {
    Profile(ProfileId),
    Skills(skills::Id),
    Device(DeviceId),
    Project(ProjectId),
}

pub type PickGroup = Rc<dyn Fn(&mut Shell, Option<String>, &mut Context<Shell>)>;
pub type PickFor = Rc<dyn Fn(&mut Shell, For, &mut Context<Shell>)>;

impl Grouped {
    pub fn group(self, state: &State) -> Option<String> {
        match self {
            Self::Profile(id) => state.profiles.get(&id)?.group.clone(),
            Self::Skills(id) => state.skills.get(id.find(state)?)?.group.clone(),
            Self::Device(id) => state.devices.get(&id)?.group.clone(),
            Self::Project(id) => state.projects.get(&id)?.group.clone(),
        }
    }

    fn put_in(self, group: Option<String>, state: &State) -> Option<Change> {
        let of = match self {
            Self::Profile(id) => settings::Grouped::Profile(id),
            Self::Skills(id) => settings::Grouped::Skills(id.find(state)?.clone()),
            Self::Device(id) => settings::Grouped::Device(id),
            Self::Project(id) => settings::Grouped::Project(id),
        };
        Some(Change::Group { of, group })
    }

    fn what_none_means(self) -> &'static str {
        match self {
            Self::Project(_) => "",
            _ => "For every project",
        }
    }
}

pub fn waits_for_a_project(it: Grouped, group: Option<&String>, state: &State) -> Option<String> {
    nobody_is_in(group.filter(|_| !matches!(it, Grouped::Project(_)))?, state)
}

fn nobody_is_in(group: &String, state: &State) -> Option<String> {
    let mut projects = state.projects.values();
    let has_one = projects.any(|project| project.group.as_ref() == Some(group));
    (!has_one).then(|| format!("No project is in {group}, so nothing can use it."))
}

impl Shell {
    pub fn group_lines_of(&self, it: Grouped, cx: &App) -> Vec<Line> {
        let now = it.group(&self.hub.read(cx).index.state);
        let pick: PickGroup = Rc::new(move |shell, group, cx| {
            if let Some(change) = it.put_in(group, &shell.hub.read(cx).index.state) {
                shell.change(change, cx);
            }
        });
        self.group_lines(now.as_ref(), it.what_none_means(), &pick, cx)
    }

    pub fn group_lines(
        &self,
        now: Option<&String>,
        what_none_means: &str,
        pick: &PickGroup,
        cx: &App,
    ) -> Vec<Line> {
        let line = |group: Option<String>, detail: &str| {
            let (words, pick) = (group.clone().unwrap_or_else(|| "None".into()), pick.clone());
            Line {
                on: now == group.as_ref(),
                detail: detail.to_owned(),
                ..Line::new(words, move |shell, _, cx| pick(shell, group.clone(), cx))
            }
        };
        let mut lines = vec![line(None, what_none_means)];
        let mut groups = place::groups(&self.hub.read(cx).index.state);
        groups.extend(now.cloned());
        lines.extend(groups.into_iter().map(|group| line(Some(group), "")));
        below(lines, [new_group(pick.clone())])
    }

    pub fn show_who_uses_it(
        &mut self,
        key: &'static str,
        now: &For,
        pick: &PickFor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        let line = |is_for: For| {
            let (words, pick) = (connectors::used_by(index, &is_for), pick.clone());
            Line {
                on: *now == is_for,
                ..Line::new(words, move |shell, _, cx| pick(shell, is_for.clone(), cx))
            }
        };
        let mut groups = place::groups(&index.state);
        groups.extend(now.group().cloned());
        let groups = groups.into_iter().map(|group| line(For::Group(group)));
        let mut projects: Vec<_> = index.state.real_projects().collect();
        projects.sort_by_key(|(_, its)| its.name.to_lowercase());
        let projects = projects.into_iter();
        let projects = projects.map(|(id, _)| line(For::Project(*id)));
        let mut lines = vec![line(For::Every)];
        for (heading, all) in [
            ("Groups", groups.collect::<Vec<_>>()),
            ("Projects", projects.collect()),
        ] {
            if !all.is_empty() {
                lines.push(Line::heading(heading));
                lines.extend(all);
            }
        }
        let pick = pick.clone();
        let new = new_group(Rc::new(move |shell, group, cx| {
            pick(shell, For::in_group(group), cx);
        }));
        let at = self.spots.menu(key);
        self.show_menu_of("projects", at, below(lines, [new]), window, cx);
    }

    pub fn used_by_row(&self, id: ConnectorId, cx: &mut Context<Self>) -> Stateful<Div> {
        let index = &self.hub.read(cx).index;
        let its = index.state.connectors.get(&id);
        let now = its.map(|its| its.is_for.clone()).unwrap_or_default();
        let words = connectors::used_by(index, &now);
        let alone = now.group().and_then(|its| nobody_is_in(its, &index.state));
        let pick: PickFor = Rc::new(move |shell, is_for, cx| {
            let connector = id;
            shell.change(Change::ConnectorFor { connector, is_for }, cx);
        });
        let select = ui::select("used-by", None, words.clone(), &self.spots, cx)
            .aria_label(format!("Used by: {words}"))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.show_who_uses_it("used-by", &now, &pick, window, cx);
            }));
        let row = Row::new("Used by").detail(alone.unwrap_or_default());
        row.control(select).render(cx)
    }

    pub fn who_uses_the_new_one(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        let now = self.setup.as_ref()?.is_for.clone();
        let is_decided = matches!(self.at, At::AddConnector(_));
        if is_decided || (now == For::Every && place::groups(&index.state).is_empty()) {
            return None;
        }
        let words = connectors::used_by(index, &now);
        let pick: PickFor = Rc::new(|shell, is_for, cx| {
            if let Some(setup) = &mut shell.setup {
                setup.is_for = is_for;
            }
            cx.notify();
        });
        let select = ui::select("new-used-by", None, words.clone(), &self.spots, cx)
            .bg(look(cx).raise_3)
            .aria_label(format!("Used by: {words}"))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.show_who_uses_it("new-used-by", &now, &pick, window, cx);
            }));
        Some(line_of_new("Used by", select))
    }

    pub fn group_of_new(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = &self.hub.read(cx).index.state;
        let setup = self.setup.as_ref()?;
        if place::groups(state).is_empty() {
            return None;
        }
        let now = setup.group.clone();
        let words = now.clone().unwrap_or_else(|| "None".into());
        let pick: PickGroup = Rc::new(|shell, group, cx| {
            if let Some(setup) = &mut shell.setup {
                setup.group = group;
            }
            cx.notify();
        });
        let select = ui::select("new-group", None, words.clone(), &self.spots, cx)
            .bg(look(cx).raise_3)
            .aria_label(format!("Group: {words}"))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("new-group");
                let lines = shell.group_lines(now.as_ref(), "For every project", &pick, cx);
                shell.show_menu_of("groups", at, lines, window, cx)
            }));
        Some(line_of_new("Group", select))
    }

    pub fn show_group_menu(
        &mut self,
        it: Grouped,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lines = self.group_lines_of(it, cx);
        self.show_menu_of("groups", at, lines, window, cx);
    }
}

fn line_of_new(name: &'static str, select: Stateful<Div>) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(div().font_weight(FontWeight::MEDIUM).child(name))
        .child(select)
        .into_any_element()
}

fn new_group(pick: PickGroup) -> Line {
    Line::new("New group…", move |shell, window, cx| {
        let pick = pick.clone();
        shell.ask_for(
            "What's the new group called? Something like Work or Personal.",
            "",
            "Add group",
            move |shell, typed, _, cx| {
                let state = &shell.hub.read(cx).index.state;
                match place::group(state, &typed) {
                    Ok(group) => {
                        pick(shell, Some(group), cx);
                        Ok(())
                    }
                    Err(why) => Err(sentence(&why)),
                }
            },
            window,
            cx,
        );
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::Project;
    use std::prelude::v1::test;

    #[test]
    fn a_group_without_a_project_says_nothing_can_use_it() {
        let mut state = State::default();
        let (work, it) = ("Work".to_owned(), Grouped::Profile(ProfileId::made_at(1)));
        let project = ProjectId::made_at(1);
        assert!(waits_for_a_project(it, Some(&work), &state).is_some());
        assert_eq!(waits_for_a_project(it, None, &state), None);
        let own = Grouped::Project(project);
        assert_eq!(waits_for_a_project(own, Some(&work), &state), None);
        let group = Some(work.clone());
        let its = Project {
            group,
            ..Project::default()
        };
        state.projects.insert(project, its);
        assert_eq!(waits_for_a_project(it, Some(&work), &state), None);
    }
}
