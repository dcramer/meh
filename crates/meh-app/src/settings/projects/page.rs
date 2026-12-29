use crate::{
    groups::Grouped,
    icon_tiles,
    rows::{Head, Row, failed, group, needs_you, panel, section, section_of},
    settings::{
        ProjectIconBusy,
        connectors::{ADD_CONNECTOR, row_layout::name_and_host},
        habitat::HabitatOf,
    },
    shell::{At, Shell},
    theme::{button_ground, button_pointed_at, look},
    ui::{self, Ring as _, Weight, mono},
    ui_inspector::{self, Named as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    connectors::differing_in,
    project_icon::{self, PROJECT_TINT_COUNT, ProjectIcon},
    project_page::{
        From, LeadsTo, NO_INSTRUCTIONS, SetupFailed, Shared, WITHOUT_INSTRUCTIONS, not_added,
        setup_failed, shared_connectors, shared_skills, sign_in_problems,
    },
    prompts::{NEW_SKILL, WRITE_INSTRUCTIONS, fix_setup},
    query::Shows,
    skills::details::Which,
};
use meh_link::{
    api::{
        project_guide::ProjectGuide,
        projects::{DiscoverProjectIcon, SetProjectIcon},
        settings::{Change, SetupPart},
    },
    pairing::Bytes,
    shared::{ProjectIconOverride, Setup, ToolOwner},
};
use meh_proto::id::ProjectId;
use std::io::Read as _;

const LARGEST_ICON_UPLOAD: u64 = 1024 * 1024;

pub const ITS_SKILLS: &str = "a project's skills";
pub const ITS_CONNECTORS: &str = "a project's connectors";
const IN_A_THREAD: &str = "in-a-thread";
const LEAST_NAME: f32 = 118.;
const MOST_NAME: f32 = 220.;
const UNDER: Pixels = px(32.);

impl Shell {
    pub fn render_project(
        &mut self,
        id: ProjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(project) = self.hub.read(cx).index.state.projects.get(&id).cloned() else {
            return vec![];
        };
        let from = self.where_from(id, &project, cx);
        let from = if project.remote.is_some() {
            mono(from).text_color(look(cx).quiet).into_any_element()
        } else {
            ui::quiet(from, cx)
                .text_size(ui::CONTROL)
                .into_any_element()
        };
        let more = ui::more("project", &self.spots, &self.holes, cx)
            .bg(button_ground(&look(cx)))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("project");
                shell.show_project_menu(id, at, window, cx)
            }));
        let group = self.group_select(Grouped::Project(id), "No group", cx);
        let head = Head::new(project.name)
            .below(self.at, &cx.weak_entity(), cx)
            .about(from)
            .action(group)
            .action(more);
        let read = self.guide_of(id);
        let mut page = vec![head.render()];
        page.extend(self.problems_of_project(id, cx));
        page.push(self.project_icon_of(id, &project.icon, window, cx));
        page.push(self.instructions_of(id, &read, window, cx));
        page.push(self.skills_of(id, &read, window, cx));
        page.push(self.connectors_of(id, window, cx));
        if !project.is_folder {
            page.push(self.environment_of(id, &project.setup, window, cx));
        }
        page.extend(self.render_folders_of(id, cx));
        page
    }

    fn project_icon_of(
        &self,
        id: ProjectId,
        current_override: &Option<ProjectIconOverride>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let hub = self.hub.read(cx);
        let icons = project_icon::all(&hub.index.state.projects);
        let current_icon = icons.get(&id).cloned().unwrap_or(ProjectIcon::Monogram {
            label: "?".to_owned(),
            tint: 0,
            image: None,
        });
        let (label, tint, has_image) = match &current_icon {
            ProjectIcon::Monogram { label, tint, image } => (label.clone(), *tint, image.is_some()),
            ProjectIcon::Chat => ("?".to_owned(), 0, false),
        };
        let preview =
            icon_tiles::project_tile(&current_icon, px(26.), px(6.), px(13.), px(11.), hub, cx);
        let work = self.fields.project_icons.get(&id);
        let busy = work.and_then(|it| it.busy);
        let is_busy = busy.is_some();
        let message = work.and_then(|it| it.message.clone());
        let swatches = (0..PROJECT_TINT_COUNT).map(|index| {
            let (s_bg, _) = look.project_tint(index);
            let selected = !has_image && tint == index;
            let current = current_override.clone();
            div()
                .id(("icon-tint", index as usize))
                .role(Role::Button)
                .named(format!("Icon colour {}", index + 1))
                .when(!is_busy, |it| it.tab_index(0).cursor_pointer())
                .when(is_busy, |it| it.opacity(0.5))
                .flex_none()
                .size(px(20.))
                .rounded_full()
                .bg(s_bg)
                .children(ui_inspector::off(is_busy))
                .ring(look.focus)
                .border_2()
                .border_color(if selected { look.text } else { s_bg })
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if shell
                        .fields
                        .project_icons
                        .get(&id)
                        .and_then(|it| it.busy)
                        .is_some()
                    {
                        return;
                    }
                    shell.fields.project_icons.remove(&id);
                    let mut next = current.clone().unwrap_or_default();
                    next.tint = Some(index);
                    next.image = None;
                    shell.change(
                        Change::ProjectIcon {
                            project: id,
                            icon: Some(next),
                        },
                        cx,
                    );
                }))
        });
        let current_for_letters = current_override.clone();
        let default_label = label.clone();
        let letters_value = current_override
            .as_ref()
            .and_then(|it| it.label.clone())
            .unwrap_or_else(|| label.clone());
        let letters_width = steady_button_width(&["Letters…"], &[], window);
        let letters = steady_action_button(
            "icon-letters",
            "Letters…",
            "Letters…",
            None,
            is_busy,
            letters_width,
            cx,
        )
        .on_click(cx.listener(move |shell, _, window, cx| {
            if shell
                .fields
                .project_icons
                .get(&id)
                .and_then(|it| it.busy)
                .is_some()
            {
                return;
            }
            let current = current_for_letters.clone();
            let default_label = default_label.clone();
            shell.ask_for(
                "Project icon letters (1–2 characters)",
                &letters_value,
                "Save",
                move |shell, typed, _, cx| {
                    shell.fields.project_icons.remove(&id);
                    let trimmed = typed.trim();
                    let mut next = current.clone().unwrap_or_default();
                    next.image = None;
                    let had_custom_label = current
                        .as_ref()
                        .and_then(|it| it.label.as_deref())
                        .is_some();
                    let unchanged_default = !had_custom_label
                        && trimmed
                            .chars()
                            .flat_map(char::to_uppercase)
                            .eq(default_label.chars());
                    next.label =
                        (!trimmed.is_empty() && !unchanged_default).then(|| trimmed.to_owned());
                    let icon = (!next.is_empty()).then_some(next);
                    shell.change(Change::ProjectIcon { project: id, icon }, cx);
                },
                window,
                cx,
            );
        }));
        let image_width = steady_button_width(&["Image…", "Replace…"], &["Saving…"], window);
        let find_width = steady_button_width(&["Find in repo"], &["Looking…"], window);
        let reset_width = steady_button_width(&["Reset"], &[], window);
        let image_label = if has_image { "Replace…" } else { "Image…" };
        let image_uploading = busy == Some(ProjectIconBusy::Uploading);
        let image_btn = steady_action_button(
            "icon-image",
            image_label,
            image_label,
            image_uploading.then_some("Saving…"),
            is_busy,
            image_width,
            cx,
        )
        .on_click(cx.listener(move |shell, _, window, cx| {
            shell.choose_project_icon_image(id, window, cx);
        }));
        let expected_for_find = current_override.clone();
        let finding = busy == Some(ProjectIconBusy::Finding);
        let find_btn = steady_action_button(
            "icon-find",
            "Find in repo",
            "Find in repo",
            finding.then_some("Looking…"),
            is_busy,
            find_width,
            cx,
        )
        .on_click(cx.listener(move |shell, _, _, cx| {
            shell.discover_project_icon(id, expected_for_find.clone(), cx);
        }));
        let reset = if current_override.is_some() {
            steady_action_button(
                "icon-reset",
                "Reset",
                "Reset",
                None,
                is_busy,
                reset_width,
                cx,
            )
            .on_click(cx.listener(move |shell, _, _, cx| {
                if shell
                    .fields
                    .project_icons
                    .get(&id)
                    .and_then(|it| it.busy)
                    .is_some()
                {
                    return;
                }
                shell.fields.project_icons.remove(&id);
                shell.change(
                    Change::ProjectIcon {
                        project: id,
                        icon: None,
                    },
                    cx,
                );
            }))
            .into_any_element()
        } else {
            div()
                .flex_none()
                .w(reset_width)
                .h(px(28.))
                .into_any_element()
        };
        let separator = div().flex_none().w(px(1.)).h(px(16.)).bg(look.line);
        let controls = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(5.))
                    .children(swatches),
            )
            .child(letters)
            .child(separator)
            .child(image_btn)
            .child(find_btn)
            .child(reset);
        let detail = match message {
            Some(words) => words,
            None if has_image => "Pick a colour or Reset to use letters.".to_owned(),
            None => "Shown wherever this project appears.".to_owned(),
        };
        let header = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .size(px(26.))
                    .items_center()
                    .justify_center()
                    .child(preview),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .text_size(ui::CONTROL)
                            .font_weight(FontWeight::MEDIUM)
                            .child("Icon"),
                    )
                    .child(
                        ui::quiet(detail.clone(), cx)
                            .id("icon-detail")
                            .h(px(20.))
                            .line_height(px(20.))
                            .min_w_0()
                            .truncate()
                            .tooltip(ui::tip(detail, &self.holes)),
                    ),
            );
        let row = panel(cx)
            .id("Icon")
            .flex_col()
            .flex_nowrap()
            .items_start()
            .gap(px(10.))
            .child(header)
            .child(controls);
        section("Appearance", [row])
    }

    fn choose_project_icon_image(
        &mut self,
        project: ProjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .fields
            .project_icons
            .get(&project)
            .and_then(|it| it.busy)
            .is_some()
        {
            return;
        }
        let Some(link) = self.hub.read(cx).link.clone() else {
            return;
        };
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose icon".into()),
        };
        let asked = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |shell, cx| {
            let Ok(Ok(Some(mut paths))) = asked.await else {
                return;
            };
            let Some(path) = paths.pop() else {
                return;
            };
            let started = shell.update(cx, |shell, cx| {
                let entry = shell.fields.project_icons.entry(project).or_default();
                if entry.busy.is_some() {
                    return None;
                }
                entry.generation = entry.generation.wrapping_add(1);
                entry.busy = Some(ProjectIconBusy::Uploading);
                entry.message = None;
                let generation = entry.generation;
                cx.notify();
                Some(generation)
            });
            let Ok(Some(generation)) = started else {
                return;
            };
            let read = cx
                .background_spawn(async move {
                    let file = std::fs::File::open(&path)
                        .map_err(|_| "Couldn't open that file.".to_owned())?;
                    let mut bytes = Vec::new();
                    file.take(LARGEST_ICON_UPLOAD + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|_| "Couldn't read that file.".to_owned())?;
                    if bytes.len() as u64 > LARGEST_ICON_UPLOAD {
                        return Err("That image is too large (1 MB max).".to_owned());
                    }
                    Ok(bytes)
                })
                .await;
            let outcome = match read {
                Ok(bytes) => link
                    .tell(SetProjectIcon {
                        project,
                        bytes: Bytes(bytes),
                    })
                    .await
                    .map(|_| None)
                    .unwrap_or_else(|why| Some(why.to_string())),
                Err(why) => Some(why),
            };
            let _ = shell.update(cx, |shell, cx| {
                let Some(entry) = shell.fields.project_icons.get_mut(&project) else {
                    return;
                };
                if entry.generation != generation {
                    return;
                }
                entry.busy = None;
                entry.message = outcome;
                cx.notify();
            });
        })
        .detach();
    }

    fn discover_project_icon(
        &mut self,
        project: ProjectId,
        expected: Option<ProjectIconOverride>,
        cx: &mut Context<Self>,
    ) {
        if self
            .fields
            .project_icons
            .get(&project)
            .and_then(|it| it.busy)
            .is_some()
        {
            return;
        }
        let Some(link) = self.hub.read(cx).link.clone() else {
            return;
        };
        let entry = self.fields.project_icons.entry(project).or_default();
        entry.generation = entry.generation.wrapping_add(1);
        entry.busy = Some(ProjectIconBusy::Finding);
        entry.message = None;
        let generation = entry.generation;
        cx.notify();
        cx.spawn(async move |shell, cx| {
            let outcome = match link.tell(DiscoverProjectIcon { project, expected }).await {
                Ok(found) if found.icon.is_some() || found.superseded => None,
                Ok(_) => Some("No icon found in this repository.".to_owned()),
                Err(why) => Some(why.to_string()),
            };
            let _ = shell.update(cx, |shell, cx| {
                let Some(entry) = shell.fields.project_icons.get_mut(&project) else {
                    return;
                };
                if entry.generation != generation {
                    return;
                }
                entry.busy = None;
                entry.message = outcome;
                cx.notify();
            });
        })
        .detach();
    }

    fn problems_of_project(&self, id: ProjectId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        let setup = setup_failed(index, id);
        let signs_in = sign_in_problems(index, id);
        let setup = setup.map(|its| self.setup_problem(id, its, cx));
        let signs_in = signs_in.into_iter().map(|(it, words)| {
            let button = self.sign_in_button(it, "Sign in", false, cx);
            Row::new(words)
                .lead(needs_you(cx))
                .control(button)
                .render(cx)
        });
        let rows: Vec<_> = setup.into_iter().chain(signs_in).collect();
        (!rows.is_empty()).then(|| group(rows))
    }

    fn setup_problem(
        &self,
        id: ProjectId,
        its: SetupFailed,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let threads = &self.hub.read(cx).index.threads;
        let title = its.said_in.and_then(|(thread, _)| threads.get(&thread));
        let title = title.map(|listed| listed.summary.title.clone());
        let words = fix_setup(&its.script, title.as_deref());
        let see = its.said_in.map(|(thread, seq)| {
            ui::button("see-output", "See output", Weight::Plain, cx).on_click(cx.listener(
                move |shell, _, window, cx| shell.go_and_find(thread, seq, vec![], window, cx),
            ))
        });
        let fix = self.in_a_thread(id, "Fix in a thread", words, cx);
        let buttons = div().flex().gap(px(8.)).children(see).child(fix);
        failed("The setup script failed", cx)
            .detail(its.on)
            .control(buttons)
            .render(cx)
    }

    fn in_a_thread(
        &self,
        project: ProjectId,
        label: &'static str,
        words: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (id, words) = (format!("{IN_A_THREAD}-{label}"), words.into());
        ui::button(SharedString::from(id), label, Weight::Plain, cx).on_click(
            cx.listener(move |shell, _, window, cx| {
                shell.begin_thread(project, &words, window, cx)
            }),
        )
    }

    fn instructions_of(
        &self,
        id: ProjectId,
        read: &Shows<ProjectGuide>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = "Instructions";
        let Some(guide) = read.here() else {
            return section_of(title, div(), self.not_read(read, cx));
        };
        if guide.instructions.is_empty() {
            let write = self.in_a_thread(id, "Write in a thread", WRITE_INSTRUCTIONS, cx);
            let row = Row::new(NO_INSTRUCTIONS).detail(WITHOUT_INSTRUCTIONS);
            return section(title, [row.control(write).render(cx)]);
        }
        let its = guide.instructions.iter();
        let width = width_of_names(its.clone().map(|it| &*it.path), window);
        let rows = its.map(|it| {
            let of = Which::Project {
                project: id,
                sum: guide.sum.clone(),
                path: it.path.clone(),
                name: it.path.clone(),
            };
            self.line_of_guide(of, it.headings.join(", "), width, cx)
        });
        let rows = group(rows.collect::<Vec<_>>());
        section_of(title, div(), rows)
    }

    fn not_read(&self, read: &Shows<ProjectGuide>, cx: &App) -> AnyElement {
        match read.why_not() {
            None => ui::busy("Reading", cx),
            Some(why) => ui::quiet(why, cx).text_size(ui::CONTROL).into_any_element(),
        }
    }

    fn line_of_guide(
        &self,
        of: Which,
        about: String,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let name = SharedString::from(of.name().to_owned());
        let id = SharedString::from(format!("read-{name}"));
        let parts = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(12.))
            .text_size(ui::CONTROL)
            .child(
                div()
                    .flex_none()
                    .w(width)
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.clone()),
            )
            .child(ui::quiet(about.clone(), cx).flex_1().min_w_0().truncate());
        let row = Row::new(name).in_a_line(parts);
        let row = row.opens(
            id,
            cx.listener(move |shell, _, window, cx| {
                shell.show_skill(of.clone(), None, window, cx);
            }),
        );
        row.render(cx).aria_description(about)
    }

    fn skills_of(
        &mut self,
        id: ProjectId,
        read: &Shows<ProjectGuide>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let own = read.here().map_or(&[][..], |guide| &guide.skills);
        let words = "Search its skills";
        let search = self.search_for(ITS_SKILLS, words, own.len(), window, cx);
        let found = own.iter();
        let found = found.filter(|it| search.finds(&it.name, &[Some(&*it.about)]));
        let found: Vec<_> = found.collect();
        let width = width_of_names(found.iter().map(|it| &*it.name), window);
        let sum = read.here().map_or("", |guide| &guide.sum);
        let rows = found.into_iter().map(|it| {
            let of = Which::Project {
                project: id,
                sum: sum.to_owned(),
                path: it.path.clone(),
                name: it.name.clone(),
            };
            self.line_of_guide(of, it.about.clone(), width, cx)
        });
        let mut rows: Vec<_> = rows.collect();
        let shared = shared_skills(&self.hub.read(cx).index, id);
        if !search.is_on() {
            rows.extend(self.shared_rows("shared-skills", shared, None, cx));
        }
        let add = self.in_a_thread(id, "New skill", NEW_SKILL, cx);
        if read.here().is_none() {
            let content = div().flex().flex_col().gap(px(12.));
            let content = content.child(self.not_read(read, cx));
            let shared = (!rows.is_empty()).then(|| group(rows));
            return section_of("Skills", add, content.children(shared));
        }
        let none = "This project has no skills.";
        section_of(
            "Skills",
            add,
            with_search(search.field, rows, search.typed.is_empty(), none, cx),
        )
    }

    fn connectors_of(
        &mut self,
        id: ProjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let index = &self.hub.read(cx).index;
        let (mut own, shared) = (differing_in(index, id), shared_connectors(index, id));
        let offers = self.shown_connectors(cx).found;
        let mut offers = not_added(offers, id);
        let (count, words) = (own.len() + offers.len(), "Search its connectors");
        let search = self.search_for(ITS_CONNECTORS, words, count, window, cx);
        own.retain(|it| search.finds(&it.name, &[Some(it.leads_to.as_str())]));
        offers.retain(|(it, _)| search.finds(&it.is.name, &[]));
        let own = own.into_iter();
        let own = own.map(|it| self.connector_line_of_a_project(it, id, window, cx));
        let mut rows: Vec<_> = own.collect();
        for (offer, file) in offers {
            rows.push(self.offer_line_of_a_project(offer, file, window, cx));
        }
        if !search.is_on() {
            rows.extend(self.shared_rows("shared-connectors", shared, Some(id), cx));
        }
        let add = ui::button("add-connector", ADD_CONNECTOR, Weight::Plain, cx).on_click(
            cx.listener(move |shell, _, window, cx| shell.go(At::AddConnector(id), window, cx)),
        );
        let none = "Its agents have no connectors.";
        section_of(
            "Connectors",
            add,
            with_search(search.field, rows, search.typed.is_empty(), none, cx),
        )
    }

    fn shared_rows(
        &self,
        key: &'static str,
        shared: Shared,
        turns_off_in: Option<ProjectId>,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        if shared.all.is_empty() {
            return vec![];
        }
        let is_open = self.fields.unfolded.contains(key);
        let turn = cx.listener(move |shell, _, _, cx| {
            let unfolded = &mut shell.fields.unfolded;
            if !unfolded.remove(key) {
                unfolded.insert(key);
            }
            cx.notify();
        });
        let row = Row::new(shared.title).icon("layers", cx).in_brief();
        let row = row.detail(shared.about).unfolds(key, is_open, turn);
        let all = shared.all.into_iter().filter(|_| is_open).enumerate();
        let all = all.map(|(at, from)| self.shared_row((key, at), from, turns_off_in, cx));
        let all: Vec<_> = all.collect();
        [row.render(cx)].into_iter().chain(all).collect()
    }

    fn shared_row(
        &self,
        key: (&'static str, usize),
        from: From,
        turns_off_in: Option<ProjectId>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let icon = self.emblem_of(&from.icon, icon_tiles::IN_A_ROW, cx);
        let words = name_and_host(from.name.clone().into(), None, from.about, cx);
        let who = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(12.))
            .pl(UNDER)
            .child(icon)
            .child(words);
        let switch = match from.leads_to {
            LeadsTo::Whose(whose) => turns_off_in
                .map(|project| self.switch_in_project(whose, project, from.name.clone(), true, cx)),
            LeadsTo::Skills(_) => None,
        };
        let (kept_in, to) = match from.leads_to {
            LeadsTo::Skills(mark) => ("Skills", At::Skills(mark)),
            LeadsTo::Whose(ToolOwner::Connector(id)) => ("Connectors", At::Connector(id)),
            LeadsTo::Whose(ToolOwner::Extension(id)) => ("Extensions", At::ExtensionSettings(id)),
        };
        let kept_in = ui::quiet(kept_in, cx).flex_none().into_any_element();
        let ends = [kept_in].into_iter();
        let ends = ends.chain(switch.map(IntoElement::into_any_element));
        let go = cx.listener(move |shell, _, window, cx| shell.go(to, window, cx));
        let row = Row::new(from.name).two_lines(who, ends.collect(), true);
        row.opens(key, go).render(cx)
    }

    fn environment_of(
        &mut self,
        id: ProjectId,
        setup: &Setup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let set = move |part: fn(Option<String>) -> SetupPart| {
            move |shell: &mut Self, value: String, _: &mut Window, cx: &mut Context<Self>| {
                let part = part((!value.is_empty()).then_some(value));
                shell.change(Change::SetUpWorktrees { project: id, part }, cx);
            }
        };
        let script = self.saved_field(
            "script",
            setup.script.as_deref().unwrap_or(""),
            "scripts/setup.sh",
            set(SetupPart::Script),
            window,
            cx,
        );
        let cleanup = self.saved_field(
            "cleanup",
            setup.cleanup.as_deref().unwrap_or(""),
            "docker compose down",
            set(SetupPart::Cleanup),
            window,
            cx,
        );
        let scripts = [
            ("Setup script", "When a thread starts", "script", script),
            (
                "Cleanup script",
                "Before a thread's files are deleted",
                "cleanup",
                cleanup,
            ),
        ];
        let mut rows = vec![self.habitat_row(HabitatOf::Project(id), cx)];
        rows.extend(scripts.map(|(name, detail, key, input)| {
            let row = Row::new(name).detail(detail);
            self.field_row(row, Some(key), input, true, window, cx)
                .render(cx)
        }));
        section("Environment", rows)
    }
}

fn steady_button_width(labels: &[&str], spinner_labels: &[&str], window: &Window) -> Pixels {
    let border = 2.;
    let spinner_extra = 13. + 6.;
    let plain = labels
        .iter()
        .map(|label| ui::button_width(label, window) + border);
    let busy = spinner_labels
        .iter()
        .map(|label| ui::button_width(label, window) + spinner_extra + border);
    px(plain.chain(busy).fold(0.0_f32, f32::max).ceil())
}

fn steady_action_button(
    id: &'static str,
    name: &'static str,
    label: &'static str,
    busy_label: Option<&'static str>,
    any_busy: bool,
    width: Pixels,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let (ground, pointed_at) = (button_ground(&look), button_pointed_at(&look));
    let dimmed = any_busy && busy_label.is_none();
    let base = div()
        .id(id)
        .role(Role::Button)
        .named(busy_label.unwrap_or(name))
        .when(!any_busy, |it| it.tab_index(0))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .w(width)
        .h(px(28.))
        .px(px(11.))
        .rounded(px(6.))
        .text_size(ui::CONTROL)
        .ring(look.focus)
        .bg(ground)
        .text_color(if busy_label.is_some() {
            look.quiet
        } else {
            look.text
        })
        .when(!any_busy, |it| {
            it.cursor_pointer()
                .hover(move |style| style.bg(pointed_at))
                .active(|style| style.opacity(0.7))
        })
        .when(any_busy, |it| it.cursor_default())
        .when(dimmed, |it| it.opacity(0.5))
        .children(ui_inspector::off(any_busy));
    match busy_label {
        Some(words) => base
            .child(ui::spinner(&look))
            .child(div().min_w_0().truncate().child(words)),
        None => base.child(div().min_w_0().truncate().child(label)),
    }
}

fn width_of_names<'a>(names: impl Iterator<Item = &'a str>, window: &Window) -> Pixels {
    let widths = names.map(|name| ui::width_of(name, ui::CONTROL, FontWeight::SEMIBOLD, window));
    px(widths.fold(LEAST_NAME, f32::max).min(MOST_NAME).ceil())
}

fn with_search(
    field: Option<AnyElement>,
    rows: Vec<Stateful<Div>>,
    shows_all: bool,
    none: &'static str,
    cx: &App,
) -> Div {
    let list = match rows.is_empty() {
        true if shows_all => ui::quiet(none, cx)
            .text_size(ui::CONTROL)
            .into_any_element(),
        true => ui::nothing_found(cx),
        false => group(rows),
    };
    let content = div().flex().flex_col().gap(px(12.));
    content.children(field).child(list)
}
