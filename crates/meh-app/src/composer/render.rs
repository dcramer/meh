use super::{draft_of, lists};
use crate::{
    keys,
    middle_click::{MiddleClick as _, insert, point_at},
    motion,
    overlays::Kind,
    shell::{At, Shell},
    theme::{SLAB, look},
    ui::{self, Readiness, Weight},
    ui_inspector::{self, Named as _},
};
use gpui_kit::{component::input::Textarea, prelude::FluentBuilder as _, *};
use meh_client::{
    attachments,
    column::Column,
    compose,
    drafts::Of,
    empty_states::{Moment, say},
    formatting, limits,
};
use meh_link::api::profiles::Room;
use meh_proto::id::ThreadId;

impl Shell {
    fn update_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        let listed = match self.at {
            At::Thread(thread) => index.threads.get(&thread),
            _ => None,
        };
        let words = match listed {
            Some(_) if self.space_to_start(cx).is_some() => "What should we work on?".to_owned(),
            None => "What should we work on?".to_owned(),
            Some(its)
                if its.status.your_message_goes_out_ms.is_none() && self.has_choice(1, cx) =>
            {
                "Or answer in your own words".to_owned()
            }
            Some(its) => compose::prompt(index, its),
        };
        let words = self.talks_here().map_or(words, str::to_owned);
        if self.composer.placeholder != words {
            self.composer.placeholder.clone_from(&words);
            self.composer.field().update(cx, |field, cx| {
                field.set_placeholder(words, window, cx);
            });
        }
    }

    fn render_stop(&self, thread: ThreadId, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        ui::filled_icon_button(
            ui::stop_mark(look.ink),
            "stop",
            "Stop",
            Readiness::Ready,
            cx,
        )
        .tooltip(ui::tip("Stop. Or press Esc twice", &self.holes))
        .on_click(cx.listener(move |shell, click: &ClickEvent, window, cx| {
            shell.composer.focus(window, cx);
            let is_the_rest_of_a_double_click_on_send = click.click_count() > 1;
            if !is_the_rest_of_a_double_click_on_send {
                shell.stop(thread, cx);
            }
        }))
        .into_any_element()
    }

    pub fn render_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if !self.hub.read(cx).may(meh_link::api::Scope::Operate) {
            return div()
                .w_full()
                .px(px(16.))
                .py(px(12.))
                .flex()
                .justify_center()
                .child(ui::quiet("This app can only read threads.", cx))
                .into_any_element();
        }
        if let Some(thread) = self.expired(cx) {
            return self.render_goes_on(thread, cx);
        }
        if self.why_unavailable(cx).is_some() {
            return Empty.into_any_element();
        }
        let look = look(cx);
        self.update_placeholder(window, cx);
        let running = self.running(cx);
        let empty = self.is_composer_empty(cx);
        let asks_to_stop = running.is_some_and(|thread| self.escape.asks_to_stop(thread)) && empty;
        if !asks_to_stop {
            self.escape.forget_to_ask();
        }
        let hub = self.hub.read(cx);
        let is_missing_a_choice = match self.at {
            At::New(project) => project.is_none() || self.profile(cx).is_none(),
            At::Thread(thread) => {
                let start = hub.board.space_start(thread);
                start.is_some_and(|(_, start)| start.profile.is_none())
            }
            _ => false,
        };
        let is_arriving = draft_of(self.at).is_some_and(|of| hub.is_arriving(&of));
        let looks_off = empty || is_missing_a_choice || is_arriving;
        let shell = cx.weak_entity();
        let field = Textarea::new(self.composer.field())
            .text_size(ui::text::BODY)
            .appearance(false)
            .bordered(false)
            .aria_label("Message")
            .token(lists::render)
            .on_paste(move |item, _, cx| {
                shell
                    .update(cx, |shell, cx| shell.pasted(item, cx))
                    .unwrap_or(false)
            });
        let now = meh_client::now_ms();
        let left = self.room_left(cx);
        let others = matches!(self.at, At::New(Some(project))
            if compose::another_has_room(&hub.index, project, &self.composer.start, now));
        let offers = others && left.as_ref().is_some_and(|(_, room)| room.is_out());
        let start = &self.composer.start;
        let notice = match self.at {
            At::New(project) => project
                .and_then(|project| compose::notice(&hub.index, project, start, now))
                .or_else(|| self.why_no_agent_is_ready(cx)),
            At::Thread(thread) if hub.board.space_start(thread).is_some() => hub
                .board
                .space_start(thread)
                .and_then(|(space, start)| compose::space::notice(&hub.index, space, &start, now))
                .or_else(|| self.why_no_agent_is_ready(cx)),
            _ => left
                .as_ref()
                .and_then(|(name, room)| limits::thread_notice(name, room, now)),
        };
        let on_tab = self.has_active_tab();
        let column = self.column();
        let bleed = px(column.bleed);
        let margin = px(column.beside_ground());
        let widest = px(column.widest_ground());
        self.can_join = notice.is_none();
        let joined = self.can_join && self.has_a_queue(cx);
        let number = self.number_typed(cx);
        self.page.update(cx, |page, _| page.set_number(number));
        let send_at = match left {
            Some((_, Room::Out { until_ms })) => Some(until_ms),
            _ => None,
        };
        let send_tone = if looks_off { look.faint } else { look.ink };
        let send_shows = match send_at {
            Some(until) => div()
                .child(format!("Send at {}", formatting::when(until, now)))
                .into_any_element(),
            None => ui::icon("arrow-up")
                .text_color(send_tone)
                .into_any_element(),
        };
        let readiness = match (empty, looks_off) {
            (true, _) => Readiness::Off,
            (false, true) => Readiness::MissesSomething,
            (false, false) => Readiness::Ready,
        };
        let send = ui::filled_icon_button(send_shows, "send", "Send", readiness, cx)
            .tooltip(ui::tip(
                format!("Send. {} for a new line", keys::shown(keys::NEW_LINE)),
                &self.holes,
            ))
            .when(send_at.is_some(), |button| {
                button
                    .w_auto()
                    .px(px(10.))
                    .text_size(ui::text::CONTROL)
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .on_click(cx.listener(|shell, _, window, cx| shell.send(window, cx)));
        let attach = ui::icon_button("attach", "paperclip", "Attach files", &self.holes, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.choose_files(window, cx)));
        let (beside, main) = match running {
            Some(thread) if empty => {
                let asks = asks_to_stop.then(|| {
                    div()
                        .flex_none()
                        .px(px(6.))
                        .child("Esc again to stop")
                        .into_any_element()
                });
                (asks, self.render_stop(thread, cx))
            }
            Some(thread) => {
                let stop = ui::button("stop-beside", "Stop", Weight::Quiet, cx)
                    .text_color(look.quiet)
                    .on_click(cx.listener(move |shell, _, _, cx| shell.stop(thread, cx)))
                    .into_any_element();
                (Some(stop), send.into_any_element())
            }
            None => (None, send.into_any_element()),
        };
        let shell = cx.weak_entity();
        let pastes = move |selected: ClipboardItem, at, window: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |shell, cx| {
                let field = shell.composer.field().clone();
                field.update(cx, |field, cx| point_at(field, at, window, cx));
                if !shell.pasted(&selected, cx) {
                    field.update(cx, |field, cx| insert(field, &selected, window, cx));
                }
            });
        };
        let place = self.chips.clone();
        let chips = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                if place.replace(bounds).size.width != bounds.size.width {
                                    window.request_animation_frame();
                                }
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .children(self.render_chips(window, cx)),
            )
            .children(beside)
            .child(attach)
            .children(self.render_talk(cx))
            .child(main);
        let box_ = div()
            .id("composer")
            .when(self.is_offering_skills(), |box_| {
                box_.key_context("List Naming")
            })
            .flex()
            .flex_col()
            .gap(px(10.))
            .w_full()
            .max_w(widest)
            .relative()
            .rounded(ui::corner::FRAME)
            .when(joined, |box_| {
                box_.rounded_t(px(0.)).border_t_1().border_color(look.line)
            })
            .bg(look.raise)
            .when(self.is_composer_drop_lit(window, cx), |box_| {
                box_.bg(look.raise_3)
            })
            .p(px(11.))
            .children(self.render_reply_to(window, cx))
            .children(self.render_artifact_origin(cx))
            .children(self.render_attached(cx))
            .child(
                div()
                    .mx(bleed - px(21.))
                    .text_size(ui::text::BODY)
                    .line_height(px(23.))
                    .on_middle_click_paste(pastes)
                    .child(field)
                    .children(ui_inspector::spot("Message")),
            )
            .child(chips)
            .child(self.holes.record())
            .child(self.spots.record_borderless("composer".into()))
            .child({
                let bounds_cell = self.composer_bounds.clone();
                canvas(
                    move |bounds, _, _| bounds_cell.set(Some(bounds)),
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0()
            })
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(look.raise_3))
            .on_drop(cx.listener(|shell, paths: &ExternalPaths, _, cx| {
                shell.attach_files(paths.paths().to_vec(), cx);
            }));
        let notice = notice.map(|words| {
            div()
                .relative()
                .flex()
                .items_center()
                .gap(px(8.))
                .w_full()
                .max_w(widest)
                .px(px(12.))
                .py(px(6.))
                .bg(look.ink)
                .text_size(ui::text::CONTROL)
                .text_color(look.quiet)
                .child(div().min_w_0().child(words))
                .when(offers, |line| {
                    line.child(
                        ui::button("pick-another", "Pick another", Weight::Quiet, cx).on_click(
                            cx.listener(|shell, _, window, cx| {
                                shell.open_picker(Kind::Profiles, window, cx)
                            }),
                        ),
                    )
                })
                .child(self.holes.record())
        });
        let is_new = matches!(self.at, At::New(_));
        div()
            .flex()
            .flex_col()
            .items_center()
            .min_h_0()
            .when(!is_new, |area| area.flex_none())
            .w_full()
            .px(margin)
            .pb(margin)
            .when(is_new || !self.can_join || (on_tab && !joined), |area| {
                area.pt(px(8.))
            })
            .map(|area| {
                if is_new {
                    area.child(self.render_greeting(notice, cx).max_w(widest).px(bleed))
                } else {
                    area.children(notice)
                }
            })
            .child(box_.flex_none())
            .into_any_element()
    }

    fn render_goes_on(&self, thread: ThreadId, cx: &mut Context<Self>) -> AnyElement {
        let column = self.column();
        let goes_on = cx.listener(move |shell, _, window, cx| {
            shell.goes_on_after(thread, window, cx);
        });
        div()
            .flex()
            .justify_center()
            .px(px(column.beside_ground()))
            .pb(px(column.beside_ground()))
            .child(
                div()
                    .flex()
                    .w_full()
                    .max_w(px(column.widest_ground()))
                    .px(px(column.bleed))
                    .child(
                        ui::button("continue", "Continue in a new thread", Weight::Plain, cx)
                            .on_click(goes_on),
                    )
                    .child(self.holes.record()),
            )
            .into_any_element()
    }

    pub fn render_tip(&self) -> Div {
        let column = self.column();
        div()
            .flex()
            .justify_center()
            .px(px(column.beside_ground()))
            .child(
                div()
                    .w_full()
                    .max_w(px(column.widest_ground()))
                    .px(px(column.bleed))
                    .child(self.tips.clone()),
            )
    }

    fn render_greeting(&self, notice: Option<Div>, cx: &App) -> Div {
        let now = meh_client::now_ms();
        let words_need = if notice.is_some() { 400. } else { 300. };
        let gap = 12.;
        let available =
            (f32::from(self.room.get()) - 2. * self.column().margin).min(Column::READING);
        let width = (available - words_need - gap).min(352.);
        let drawing = (width >= 170.).then(|| {
            let look = look(cx);
            let name = self.hub.read(cx).board.illustrations.drawing(now);
            let theme = if look.dark { "dark" } else { "light" };
            let path = format!("greetings/{name}-{theme}");
            let writing = !self.composer.value(cx).trim().is_empty();
            let frame = div()
                .relative()
                .flex_none()
                .w(px(width))
                .h(px(width * 31. / 76.));
            let draw = move |frame: Div, amount: f32| {
                let image = |suffix: &str| {
                    svg()
                        .path(format!("{path}{suffix}"))
                        .size_full()
                        .text_color(look.text)
                };
                frame
                    .when(amount < 1., |frame| frame.child(image("")))
                    .when(amount > 0., |frame| {
                        frame.child(
                            div()
                                .absolute()
                                .inset_0()
                                .bg(look.ink)
                                .opacity(amount)
                                .child(image("-writing")),
                        )
                    })
            };
            let target = if writing { 1. } else { 0. };
            if cx.reduce_motion() {
                draw(frame, target).into_any_element()
            } else {
                motion::follow(frame, "greeting", target, draw, cx)
            }
        });
        div()
            .flex()
            .items_end()
            .gap(px(gap))
            .w_full()
            .min_h_0()
            .overflow_hidden()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .pb(px(16.))
                    .child(
                        div()
                            .font_family(SLAB)
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_size(px(32.))
                            .line_height(relative(1.15))
                            .child(say(Moment::NewThread, now)),
                    )
                    .children(notice.map(|notice| notice.px(px(0.)).py(px(0.)))),
            )
            .children(drawing)
    }

    fn render_artifact_origin(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let of = match self.at {
            At::Thread(thread) => Of::Thread(thread),
            At::New(_) => Of::New,
            _ => return None,
        };
        let origin = self.hub.read(cx).drafts().artifact_origin(&of)?.clone();
        let look = look(cx);
        let clear = ui::icon_button(
            "clear-artifact-origin",
            "x",
            "Remove artifact attribution",
            &self.holes,
            cx,
        )
        .size(px(22.))
        .on_click(cx.listener(move |shell, _, _, cx| {
            shell.hub.update(cx, |hub, cx| {
                if hub.board.set_artifact_origin(&of, None) {
                    cx.notify();
                }
            });
            cx.notify();
        }));
        Some(
            div()
                .id("composer-artifact-origin")
                .named(format!("From artifact {}", origin.name))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .px(px(10.))
                .py(px(6.))
                .rounded(ui::corner::CARD)
                .bg(look.raise_2)
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .items_center()
                        .gap(px(6.))
                        .text_size(ui::text::CONTROL)
                        .child(ui::icon("layout-grid").text_color(look.quiet))
                        .child(div().text_color(look.quiet).child("From artifact"))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(look.text)
                                .child(origin.name.clone()),
                        ),
                )
                .child(clear)
                .into_any_element(),
        )
    }

    fn render_reply_to(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let At::Thread(thread) = self.at else {
            return None;
        };
        let reply = self.reply_to(window, cx)?;
        if reply.is_open_only
            && self
                .hub
                .read(cx)
                .drafts()
                .artifact_origin(&Of::Thread(thread))
                .is_some()
        {
            return None;
        }
        let look = look(cx);
        let mut shown = meh_client::replies::present(&reply);
        if let meh_proto::event::ReplyTarget::Artifact { id, .. } = &reply.to
            && let Some(icon) = self
                .hub
                .read(cx)
                .index
                .artifacts
                .get(id)
                .and_then(|summary| summary.icon.as_deref())
        {
            shown.icon = Some(ui::known_icon(icon).to_owned());
        }
        let destination = meh_client::replies::destination(&reply);
        let is_file = shown.icon.is_some();
        let is_open_only = reply.is_open_only;
        let snapshot_path = (!is_open_only)
            .then(|| {
                self.hub
                    .read(cx)
                    .drafts()
                    .reply_snapshot(&Of::Thread(thread))
                    .and_then(|file| file.path())
                    .map(std::path::Path::to_path_buf)
            })
            .flatten();
        let ambient_key = crate::composer::ambient_suppression_key(&reply.to);
        let clear_label = if is_open_only {
            "Dismiss context"
        } else {
            "Cancel reply"
        };
        let clear = ui::icon_button("clear-reply", "x", clear_label, &self.holes, cx)
            .size(px(22.))
            .on_click(cx.listener(move |shell, _, window, cx| {
                if is_open_only {
                    let tab_key = shell.active_card_id(window).map(|id| id.key);
                    shell.suppress_ambient(thread, ambient_key.clone(), tab_key);
                    cx.notify();
                } else {
                    if let Some((active_thread, tab_key, ambient)) =
                        shell.raw_ambient_reply(window, cx)
                    {
                        shell.suppress_ambient(
                            active_thread,
                            crate::composer::ambient_suppression_key(&ambient.to),
                            Some(tab_key),
                        );
                    }
                    shell.hub.update(cx, |hub, cx| {
                        hub.set_reply_to(&Of::Thread(thread), None, cx)
                    });
                }
            }));
        let secondary_icon = if snapshot_path.is_none() {
            shown.icon
        } else {
            None
        };
        let name = if is_file {
            format!("Replying to {}", shown.title)
        } else {
            "Replying to".to_owned()
        };
        let jump = div().id("reply-to-jump");
        let jump = match shown.can_jump {
            false => jump.named(name),
            true => ui::pressable_chip(jump, name, false, &look)
                .rounded(ui::corner::CONTROL)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.open_reply_destination(thread, destination.clone(), window, cx);
                })),
        };
        let jump = jump
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .px(px(4.))
            .py(px(2.))
            .child(ui::icon("reply").size(px(14.)).text_color(look.faint))
            .when_some(snapshot_path, |row, path| {
                row.child(
                    img(path)
                        .size(px(20.))
                        .flex_none()
                        .rounded(ui::corner::SMALL)
                        .object_fit(ObjectFit::Cover),
                )
            })
            .when_some(secondary_icon, |row, icon_name| {
                row.child(ui::icon(&icon_name).size(px(13.)).text_color(look.faint))
            })
            .child(
                div()
                    .flex_none()
                    .text_size(if is_file {
                        ui::text::LABEL
                    } else {
                        ui::text::NOTE
                    })
                    .text_color(if is_file { look.quiet } else { look.faint })
                    .child(shown.title),
            )
            .when_some(shown.detail, |row, detail| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(ui::text::NOTE)
                        .text_color(look.faint)
                        .child(format!("· {detail}")),
                )
            })
            .when(!shown.snippet.is_empty(), |row| {
                row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(ui::text::LABEL)
                        .text_color(look.quiet)
                        .child(shown.snippet),
                )
            });
        Some(
            div()
                .id("reply-strip")
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(6.))
                .py(px(4.))
                .rounded(ui::corner::CARD)
                .bg(look.raise_2)
                .child(jump)
                .child(clear)
                .into_any_element(),
        )
    }

    fn render_attached(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let of = draft_of(self.at)?;
        let files = self.attached(cx).to_vec();
        let pending = self.hub.read(cx).pending_attachments(&of).to_vec();
        if files.is_empty() && pending.is_empty() {
            return None;
        }
        let look = look(cx);
        let attached_cards = files.into_iter().enumerate().map(|(at, file)| {
            let card = self.composer.cards.get(&file.id).cloned().flatten();
            let (id, of) = (file.id, of.clone());
            let is_picture = attachments::picture(&file.name).is_some();
            let label = card
                .as_ref()
                .map_or_else(|| file.name.clone(), |card| card.label.clone());
            let remove = ui::icon_button(
                ("detach", at),
                "x",
                format!("Remove {label}"),
                &self.holes,
                cx,
            )
            .size(px(22.))
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.hub.update(cx, |hub, cx| hub.detaches(&of, id, cx));
            }));
            if is_picture {
                let thumb = match card.and_then(|card| card.picture) {
                    Some(picture) => img(picture)
                        .size(px(34.))
                        .rounded(ui::corner::CONTROL)
                        .object_fit(ObjectFit::Cover)
                        .into_any_element(),
                    None => div()
                        .size(px(34.))
                        .rounded(ui::corner::CONTROL)
                        .bg(look.raise)
                        .into_any_element(),
                };
                div()
                    .id(("attached-picture", at))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .h(px(42.))
                    .pl(px(4.))
                    .pr(px(5.))
                    .rounded(ui::corner::CARD)
                    .bg(look.raise_2)
                    .tooltip(ui::tip(label, &self.holes))
                    .child(thumb)
                    .child(remove)
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(42.))
                    .pl(px(10.))
                    .pr(px(6.))
                    .rounded(ui::corner::CARD)
                    .bg(look.raise_2)
                    .text_size(ui::text::NOTE)
                    .child(ui::icon("file").text_color(look.quiet))
                    .child(div().max_w(px(180.)).truncate().child(label))
                    .child(remove)
                    .into_any_element()
            }
        });
        let pending_cards = pending.into_iter().map(|item| {
            let (id, of) = (item.id, of.clone());
            let cancel = ui::icon_button(
                ("cancel-attach", id),
                "x",
                format!("Cancel {}", item.name),
                &self.holes,
                cx,
            )
            .size(px(22.))
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell
                    .hub
                    .update(cx, |hub, cx| hub.cancel_pending_attachment(&of, id, cx));
            }));
            if item.is_picture {
                let frame = div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(34.))
                    .rounded(ui::corner::CONTROL)
                    .bg(look.raise)
                    .child(ui::spinner(&look));
                div()
                    .id(("pending-picture", id))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .h(px(42.))
                    .pl(px(4.))
                    .pr(px(5.))
                    .rounded(ui::corner::CARD)
                    .bg(look.raise_2)
                    .tooltip(ui::tip(item.name, &self.holes))
                    .child(frame)
                    .child(cancel)
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(42.))
                    .pl(px(10.))
                    .pr(px(6.))
                    .rounded(ui::corner::CARD)
                    .bg(look.raise_2)
                    .text_size(ui::text::NOTE)
                    .child(ui::spinner(&look))
                    .child(
                        div()
                            .max_w(px(180.))
                            .truncate()
                            .text_color(look.quiet)
                            .child(item.name),
                    )
                    .child(cancel)
                    .into_any_element()
            }
        });
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .pb(px(4.))
                .children(attached_cards)
                .children(pending_cards)
                .into_any_element(),
        )
    }
}
