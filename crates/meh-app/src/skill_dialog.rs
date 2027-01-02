use crate::{
    overlays::{Dialog, Overlay, Then, confirmation::Confirmation, confirmation_says},
    question,
    shell::Shell,
    theme::{button_pointed_at, faint_ground, look},
    ui::{
        self, MarkdownReader, Unavailable as _, Weight,
        dialog::{self, DialogFrame, DialogSize, Header, scroll_bar},
    },
    ui_inspector::{self, Named as _},
};
use gpui_kit::*;
use meh_client::actions::InWords as _;
use meh_client::link::Link;
use meh_client::skills::details::{
    File, SHEET, Which, as_markdown, folders, is_a_page, leads_to, notices, sheet_path,
};
use meh_link::api::{
    connector_skills::{NotShown, SkillToReview},
    permissions::Question,
    skill_sources::{SetSkills, SkillIsNow, SourceSkill},
};
use std::collections::BTreeMap;

#[cfg(all(test, target_os = "linux"))]
mod tests;

const FILES: Pixels = px(210.);
const LEAST_TEXT: Pixels = px(110.);
const LEAST_TEXT_BELOW_NOTICES: Pixels = px(60.);
const BESIDE_THE_BAR: Pixels = px(14.);
const IN_A_THREAD: &str = "Edit in a thread";

struct ReadText {
    markdown: String,
    notices: Vec<String>,
}

impl ReadText {
    fn of(path: &str, text: &str, above: [&str; 2], not_shown: &NotShown) -> Self {
        let has_hidden = not_shown.hidden_characters > 0;
        Self {
            markdown: as_markdown(path, text, above, has_hidden),
            notices: notices(path, not_shown),
        }
    }
}

struct Text {
    reader: MarkdownReader,
    is_empty: bool,
    notices: Vec<String>,
}

impl Text {
    fn new(read: ReadText, cx: &mut Context<Shell>) -> Self {
        let ReadText { markdown, notices } = read;
        let reader = MarkdownReader::new(&markdown, cx);
        cx.observe(&reader.view, |_, _, cx| cx.notify()).detach();
        Self {
            reader,
            is_empty: markdown.is_empty(),
            notices,
        }
    }
}

pub struct SkillDialog {
    pub confirmation: Confirmation,
    read: usize,
    pub of: Which,
    question: Option<Box<Question>>,
    pub list: Option<Box<Dialog>>,
    once_its_on: Option<Then>,
    whole: Option<SkillToReview>,
    open: String,
    texts: BTreeMap<String, Result<Text, String>>,
    files: ScrollHandle,
    above: ScrollHandle,
    notices: ScrollHandle,
    asks: Option<Asks>,
}

impl SkillDialog {
    fn new(confirmation: Confirmation, of: Which) -> Self {
        Self {
            confirmation,
            read: 0,
            of,
            question: None,
            list: None,
            once_its_on: None,
            whole: None,
            open: SHEET.to_owned(),
            texts: BTreeMap::new(),
            files: ScrollHandle::new(),
            above: ScrollHandle::new(),
            notices: ScrollHandle::new(),
            asks: None,
        }
    }

    pub fn is_ready(&self, cx: &App) -> bool {
        let its = &self.confirmation;
        let is_there = match its.is_review() {
            true => self.shows_text(cx),
            false => self.has_been_read(),
        };
        its.is_ready() && (is_there || its.has_failed())
    }

    pub fn has_been_read(&self) -> bool {
        self.whole.is_some()
    }

    pub fn scroll_to_top(&self, cx: &App) {
        self.notices.set_offset(Point::default());
        if let Some(Ok(text)) = self.texts.get(&self.open) {
            text.reader.scroll_to_top(cx);
        }
    }

    fn shows_text(&self, cx: &App) -> bool {
        let text = self.texts.get(&self.open);
        let text = text.and_then(|text| text.as_ref().ok());
        self.has_been_read() && text.is_some_and(|text| !text.reader.is_parsing(cx))
    }

    fn above(&self, about: Option<AnyElement>, cx: &App) -> Option<AnyElement> {
        let Some(question) = &self.question else {
            return about;
        };
        let its = question::above_a_skill(question, cx).flex_none();
        let its = its.into_any_element();
        let all: Vec<_> = about.into_iter().chain([its]).collect();
        let body = dialog::scrolls("above-skill", px(10.), all, &self.above, cx);
        Some(body.flex_grow(0.).into_any_element())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Asks {
    TurnOn,
    TurnOnOrLeaveOff,
    ApproveOrLeaveOff,
    ApproveNewer,
}

impl Asks {
    fn about(skill: &SourceSkill) -> Option<Self> {
        skill.review.as_ref()?;
        Some(match skill.is {
            SkillIsNow::On => Self::ApproveNewer,
            _ if skill.was_on => Self::ApproveOrLeaveOff,
            _ => Self::TurnOnOrLeaveOff,
        })
    }

    fn words(self) -> [&'static str; 2] {
        match self {
            Self::TurnOn => ["Cancel", "Turn on"],
            Self::TurnOnOrLeaveOff => ["Leave it off", "Turn on"],
            Self::ApproveOrLeaveOff => ["Leave it off", "Approve"],
            Self::ApproveNewer => ["Not now", "Approve"],
        }
    }
}

fn scrolling_in(
    id: &'static str,
    rows: impl IntoIterator<Item = AnyElement>,
    scroll: &ScrollHandle,
) -> Div {
    let rows = div()
        .id(id)
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .children(rows);
    div().relative().child(rows).child(scroll_bar(scroll))
}

impl Shell {
    pub fn show_skill(
        &mut self,
        of: Which,
        once_its_on: Option<Then>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        self.make_way(window, cx);
        let listed = of.listed(&self.hub.read(cx).index);
        let asks = listed.and_then(|(its, id)| Asks::about(its.is.skill(id)?));
        let asks = asks.or_else(|| once_its_on.is_some().then_some(Asks::TurnOn));
        let dialog = SkillDialog {
            once_its_on,
            asks,
            ..SkillDialog::new(Confirmation::new(self.next_opened()), of)
        };
        self.reads_skill(&link, dialog, window, cx);
    }

    pub fn show_requested_skill(
        &mut self,
        link: &Link,
        confirmation: Confirmation,
        of: Which,
        question: Question,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = SkillDialog {
            question: Some(Box::new(question)),
            asks: Some(Asks::TurnOn),
            ..SkillDialog::new(confirmation, of)
        };
        self.reads_skill(link, dialog, window, cx);
    }

    pub fn show_skill_of_list(
        &mut self,
        link: &Link,
        list: Dialog,
        of: Which,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = SkillDialog {
            list: Some(Box::new(list)),
            ..SkillDialog::new(Confirmation::new(self.next_opened()), of)
        };
        self.reads_skill(link, dialog, window, cx);
    }

    fn reads_skill(
        &mut self,
        link: &Link,
        dialog: SkillDialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.list_focus.focus(window, cx);
        let (read, of) = (self.next_opened(), dialog.of.clone());
        self.over = Some(Overlay::Skill(SkillDialog { read, ..dialog }));
        cx.notify();
        let asked = of.reads(link);
        let name = of.name().to_owned();
        let asked = cx.background_spawn(async move {
            let whole = asked.await?;
            let above = [&*name, &*whole.about];
            let path = sheet_path(&whole.files);
            let text = ReadText::of(path, &whole.sheet, above, &whole.not_shown);
            Ok((text, whole))
        });
        self.ask_either(asked, window, cx, move |shell, answer, window, cx| {
            shell.skill_was_read(read, answer, window, cx);
        });
    }

    fn skill_was_read(
        &mut self,
        read: usize,
        answer: Result<(ReadText, SkillToReview), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.skill_dialog_of(read) else {
            return;
        };
        match answer {
            Ok((text, whole)) => {
                let text = Text::new(text, cx);
                dialog.texts.insert(SHEET.to_owned(), Ok(text));
                dialog.whole = Some(whole);
            }
            Err(why) if dialog.confirmation.is_review() => {
                let opened = dialog.confirmation.opened;
                if dialog.confirmation.is_shown() {
                    self.review_failed(opened, Some(why), window, cx);
                }
            }
            Err(why) => {
                let failed = format!("Couldn't read {}", dialog.of.name());
                self.dismiss(window, cx);
                self.failed(failed, &why, cx);
            }
        }
    }

    fn skill_dialog_of(&mut self, read: usize) -> Option<&mut SkillDialog> {
        match &mut self.over {
            Some(Overlay::Skill(dialog)) if dialog.read == read => Some(dialog),
            _ => None,
        }
    }

    fn skill_dialog(&mut self, opened: usize) -> Option<&mut SkillDialog> {
        match &mut self.over {
            Some(Overlay::Skill(dialog)) if dialog.confirmation.opened == opened => Some(dialog),
            _ => None,
        }
    }

    fn open_skill_file(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link(cx);
        let Some(Overlay::Skill(dialog)) = &mut self.over else {
            return;
        };
        path.clone_into(&mut dialog.open);
        dialog.scroll_to_top(cx);
        if dialog.confirmation.is_review() {
            dialog.confirmation.starts_reading();
        }
        cx.notify();
        let is_read = matches!(dialog.texts.get(path), Some(Ok(_)));
        let (Some(link), Some(whole)) = (link.filter(|_| !is_read), &dialog.whole) else {
            return;
        };
        dialog.texts.remove(path);
        let asked = dialog.of.reads_file(&link, &whole.sum, path);
        let (read, path) = (dialog.read, path.to_owned());
        let its = path.clone();
        let (name, about) = (dialog.of.name().to_owned(), whole.about.clone());
        let asked = cx.background_spawn(async move {
            let file = asked.await?;
            Ok(ReadText::of(
                &its,
                &file.text,
                [&name, &about],
                &file.not_shown,
            ))
        });
        self.ask_either(asked, window, cx, move |shell, answer, _, cx| {
            if let Some(dialog) = shell.skill_dialog_of(read) {
                let text = answer.map(|text| Text::new(text, cx));
                dialog.texts.insert(path, text);
            }
        });
    }

    pub fn turn_open_skill_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::Skill(dialog)) = &mut self.over else {
            return;
        };
        if !dialog.is_ready(cx) || dialog.confirmation.just_opened() {
            return;
        }
        if dialog.confirmation.is_review() {
            return self.answer_review(window, cx);
        }
        let sum = dialog.whole.as_ref().map(|whole| whole.sum.clone());
        let turns = sum.and_then(|sum| dialog.of.approves(sum));
        let Some(turns) = turns else {
            return;
        };
        let name = dialog.of.name();
        let turns = turns.said_as(match dialog.asks {
            Some(Asks::ApproveOrLeaveOff | Asks::ApproveNewer) => format!("approve {name}"),
            _ => format!("turn {name} on"),
        });
        dialog.confirmation.waits = true;
        let (opened, asks) = (dialog.confirmation.opened, dialog.asks.is_some());
        let once_its_on = dialog.once_its_on.clone();
        self.does_then(turns, window, cx, move |shell, answer, window, cx| {
            let is_open = shell
                .skill_dialog(opened)
                .map(|dialog| dialog.confirmation.waits = false);
            let Some(answer) = answer else {
                return Ok(());
            };
            answer?;
            if is_open.is_some() && asks {
                shell.dismiss(window, cx);
            }
            if let Some(then) = once_its_on {
                then(shell, window, cx);
            }
            Ok(())
        });
    }

    pub fn open_skill_asks(&self) -> bool {
        matches!(&self.over, Some(Overlay::Skill(dialog)) if dialog.asks.is_some())
    }

    pub fn turn_skill(&self, name: &str, turn: SetSkills, cx: &mut Context<Self>) {
        let way = if turn.yes.is_empty() { "off" } else { "on" };
        self.does(turn.said_as(format!("turn {name} {way}")), cx);
    }

    pub fn render_skill_dialog(
        &self,
        dialog: &SkillDialog,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if dialog.shows_text(cx) || !dialog.confirmation.is_shown() {
            dialog.confirmation.is_drawn();
        }
        let look = look(cx);
        let has_a_switch = matches!(dialog.asks, None | Some(Asks::ApproveNewer));
        let switch = has_a_switch
            .then(|| self.switch_of_open_skill(dialog, cx))
            .flatten();
        let close = ui::icon_button("close-skill", "x", "Close", &self.holes, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.dismiss(window, cx)));
        let path = dialog.of.path().map(str::to_owned);
        let path = path.map(|path| ui::mono(path).truncate().text_color(look.quiet));
        let edit = dialog.of.edits().map(|(project, words)| {
            ui::button("edit-in-a-thread", IN_A_THREAD, Weight::Plain, cx).on_click(cx.listener(
                move |shell, _, window, cx| shell.begin_thread(project, &words, window, cx),
            ))
        });
        let name = dialog.of.name().to_owned();
        let header = Header::new(dialog::title(
            div().min_w_0().truncate().child(name.clone()),
        ))
        .subtitle(path)
        .end(edit)
        .end(switch)
        .end(Some(close));
        let inside = match &dialog.whole {
            Some(whole) => self.inside_of_skill(dialog, whole, cx),
            None => {
                let is_coming = dialog.confirmation.is_shown();
                let reading = div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(is_coming.then(|| ui::busy("Reading", cx)));
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .children(dialog.above(None, cx))
                    .child(reading)
            }
        };
        let footer = dialog.asks;
        let footer = footer.map(|asks| self.buttons_of_skill(dialog, asks, cx));
        let says = confirmation_says(&dialog.confirmation, cx);
        DialogFrame::new("over", name, DialogSize::Reader, header)
            .body([inside.into_any_element()].into_iter().chain(says))
            .footer(footer)
            .takes_list_keys()
            .on_submit(cx.listener(|shell, _, window, cx| {
                shell.submit_overlay_dialog(window, cx);
            }))
            .on_leave(cx.listener(|shell, _, window, cx| {
                shell.dismiss_once_read(window, cx);
            }))
            .moves_window(&self.grip)
            .render(
                &self.list_focus,
                Some(("skill", dialog.confirmation.opened).into()),
                &self.holes,
                window,
                cx,
            )
    }

    fn inside_of_skill(
        &self,
        dialog: &SkillDialog,
        whole: &SkillToReview,
        cx: &mut Context<Self>,
    ) -> Div {
        let about = (!whole.about.is_empty()).then(|| {
            let about = ui::quiet(whole.about.clone(), cx).line_height(relative(1.5));
            match dialog.question {
                Some(_) => about.flex_none().pb(px(8.)).into_any_element(),
                None => about
                    .id("about-skill")
                    .flex_none()
                    .max_h(px(105.))
                    .overflow_y_scroll()
                    .into_any_element(),
            }
        });
        let files = (whole.files.len() > 1).then(|| self.files_of_skill(dialog, whole, cx));
        let body = div()
            .flex()
            .flex_1()
            .min_h(match dialog.question {
                Some(_) => LEAST_TEXT,
                None => px(0.),
            })
            .gap(px(24.))
            .pt(px(6.))
            .children(files)
            .child(self.text_of_skill(dialog, cx));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(dialog.above(about, cx))
            .child(body)
    }

    fn switch_of_open_skill(
        &self,
        dialog: &SkillDialog,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let index = &self.hub.read(cx).index;
        let (source, id) = dialog.of.listed(index)?;
        let its = source.is.skill(id)?;
        let is_on = matches!(its.is, SkillIsNow::On | SkillIsNow::Coming);
        let turn = source.turns(id, !is_on)?;
        let name = dialog.of.name().to_owned();
        let switch = ui::switch("switch-open-skill", name.clone(), is_on, cx);
        Some(switch.on_click(cx.listener(move |shell, _, window, cx| {
            if !is_on {
                return shell.turn_open_skill_on(window, cx);
            }
            shell.turn_skill(&name, turn.clone(), cx);
            if shell.open_skill_asks() {
                shell.dismiss(window, cx);
            }
        })))
    }

    fn files_of_skill(
        &self,
        dialog: &SkillDialog,
        whole: &SkillToReview,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut rows = vec![];
        for (folder, files) in folders(&whole.files) {
            if !folder.is_empty() {
                let label = ui::label(folder, cx).flex_none().pt(px(8.)).pb(px(2.));
                rows.push(label.into_any_element());
            }
            let files = files.into_iter();
            rows.extend(files.map(|file| self.file_of_skill(dialog, file, cx)));
        }
        let rows = rows
            .into_iter()
            .map(|row| div().flex_none().pb(px(4.)).child(row).into_any_element());
        scrolling_in("skill-files", rows, &dialog.files)
            .flex_none()
            .w(FILES)
    }

    fn file_of_skill(
        &self,
        dialog: &SkillDialog,
        file: File,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let is_open = file.path == dialog.open;
        let since = file.since.map(|words| {
            ui::quiet(words, cx)
                .text_size(ui::text::NOTE)
                .flex_none()
                .into_any_element()
        });
        let others = file.notes.iter().skip(usize::from(file.has_hidden));
        let others: Vec<_> = others
            .map(|words| {
                let words = ui::quiet(*words, cx).text_size(ui::text::NOTE).flex_none();
                words.into_any_element()
            })
            .collect();
        let warning = file.has_hidden.then(|| {
            ui::icon(meh_client::icons::WARNING)
                .size(px(14.))
                .flex_none()
                .text_color(look.needs_you)
        });
        let says = [&*file.shown_path]
            .into_iter()
            .chain(file.notes.iter().copied());
        let says: Vec<_> = says.collect();
        let colour = if is_open { look.text } else { look.quiet };
        let ground = match is_open {
            true => button_pointed_at(&look),
            false => faint_ground(&look),
        };
        let row = div()
            .id(SharedString::from(format!("file-{}", file.path)))
            .w_full()
            .h(px(30.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(ui::corner::CONTROL)
            .text_color(colour)
            .child(ui::icon(file.icon).size(px(14.)).text_color(colour))
            .child(div().flex_1().min_w_0().truncate().child(file.name))
            .children(since)
            .children(others)
            .children(warning)
            .tooltip(ui::tip(says.join("\n"), &self.holes));
        if file.is_gone {
            return row
                .role(Role::Button)
                .named(says.join(", "))
                .bg(ground)
                .opacity(0.5)
                .children(ui_inspector::off(true))
                .into_any_element();
        }
        ui::highlighted_row(row, says.join(", "), is_open, &look)
            .bg(ground)
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.open_skill_file(&file.path, window, cx);
            }))
            .into_any_element()
    }

    fn text_of_skill(&self, dialog: &SkillDialog, cx: &mut Context<Self>) -> Div {
        let look = look(cx);
        let shown = match dialog.texts.get(&dialog.open) {
            None => ui::busy("Reading", cx),
            Some(Err(why)) => ui::quiet(ui::sentence(why), cx).into_any_element(),
            Some(Ok(text)) if text.reader.is_parsing(cx) => ui::busy("Reading", cx),
            Some(Ok(text)) if text.is_empty => {
                ui::quiet("This file is empty", cx).into_any_element()
            }
            Some(Ok(text)) => {
                let shell = cx.weak_entity();
                let follow = move |url: &str, window: &mut Window, cx: &mut App| {
                    let _ = shell.update(cx, |shell, cx| shell.follow_in_skill(url, window, cx));
                };
                let under_code = is_a_page(&dialog.open).then(|| faint_ground(&look));
                let text = text
                    .reader
                    .render_in_dialog(BESIDE_THE_BAR, under_code, cx, follow);
                text.min_h(LEAST_TEXT_BELOW_NOTICES).into_any_element()
            }
        };
        let read = dialog.texts.get(&dialog.open);
        let notices = read.and_then(|read| read.as_ref().ok());
        let notices = notices.into_iter().flat_map(|text| &text.notices);
        let notices = notices.map(|words| {
            let icon = ui::icon(meh_client::icons::WARNING).text_color(look.needs_you);
            div()
                .flex_none()
                .flex()
                .gap(px(8.))
                .child(icon.flex_none().mt(px(2.)))
                .child(div().flex_1().min_w_0().child(words.clone()))
                .into_any_element()
        });
        let notices: Vec<_> = notices.collect();
        let notices = (!notices.is_empty()).then(|| {
            dialog::scrolls("skill-notices", px(8.), notices, &dialog.notices, cx)
                .flex_grow(0.)
                .mr(BESIDE_THE_BAR)
        });
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .pt(px(4.))
            .children(notices)
            .child(shown)
    }

    fn follow_in_skill(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::Skill(dialog)) = &self.over else {
            return;
        };
        let files = dialog.whole.as_ref().map_or(&[][..], |it| &it.files);
        match leads_to(&dialog.open, url, files) {
            Some(path) => self.open_skill_file(&path, window, cx),
            None => self.open_link(url, window, cx),
        }
    }

    fn buttons_of_skill(&self, dialog: &SkillDialog, asks: Asks, cx: &mut Context<Self>) -> Div {
        let its = &dialog.confirmation;
        let is_closed = its.waits || its.is_over();
        let leaves_off =
            !is_closed && matches!(asks, Asks::TurnOnOrLeaveOff | Asks::ApproveOrLeaveOff);
        let of = leaves_off.then(|| dialog.of.clone());
        let [leave, does] = asks.words();
        let question = dialog.question.as_ref();
        let does = question.map_or(does, |question| &question.button);
        let leave = if is_closed { "Close" } else { leave };
        let leave = ui::button("leave-skill", leave, Weight::Plain, cx);
        let leave = leave.on_click(cx.listener(move |shell, _, window, cx| {
            shell.dismiss(window, cx);
            let index = &shell.hub.read(cx).index;
            let left = of.as_ref().and_then(|of| {
                let (source, id) = of.listed(index)?;
                source.is.skill(id)?.review.as_ref()?;
                Some((of.name(), source.turns(id, false)?))
            });
            if let Some((name, turn)) = left {
                shell.turn_skill(name, turn, cx);
            }
        }));
        let is_ready = dialog.is_ready(cx);
        let turn = its.agree(does.to_owned()).map(|does| {
            ui::button(("turn-skill-on", its.revision), does, Weight::Main, cx)
                .unavailable(!is_ready, Weight::Main, cx)
                .children(ui::working(its.waits, cx))
                .on_click(cx.listener(|shell, click, window, cx| {
                    shell.agree_by_click(click, |shell| shell.turn_open_skill_on(window, cx));
                }))
        });
        let buttons = [leave].into_iter().chain(turn);
        dialog::footer(None, buttons.map(IntoElement::into_any_element))
    }
}
