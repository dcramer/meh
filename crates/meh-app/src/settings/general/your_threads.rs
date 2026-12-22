use super::TestReport;
use crate::{
    look::look,
    names,
    over::Line,
    panel::{Listed, Stands},
    rows::{Row, section},
    settings::habitat::HabitatOf,
    shell::Shell,
    ui::{self, Weight, sentence},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    connectors::{self, Row as SignIn},
    words,
};
use meh_link::{
    api::{
        Hidden,
        exports::{GoesTo, RemoveExport, SetExport, TryExport},
        settings::Change,
        work::{Key, Kind},
    },
    shared::ExportTo,
};
use meh_proto::extension::{ExtensionId, ours_in};

const HIDDEN: &str = "••••••••";
const SENDS_THREADS: &str = "sends-threads";
const WHAT_IS_SENT: &str = "All of each turn, once it's done.";

#[derive(Default)]
pub struct Unsent {
    chose: Option<To>,
    ended: Option<String>,
    draft: Draft,
    refused: Option<(Typed, String)>,
    test: Option<TestReport>,
    tested: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum To {
    Off,
    Extension(ExtensionId),
    OpenTelemetry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Needs {
    Nothing,
    SignIn(ExtensionId),
    ItsSettings(ExtensionId),
    Address,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Typed {
    Address,
    Header,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Draft {
    address: Option<String>,
    header: Option<Header>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Header {
    name: Option<String>,
    key: Option<Hidden>,
}

impl To {
    fn now(now: Option<&GoesTo>) -> Self {
        match now {
            None => Self::Off,
            Some(GoesTo::Yours(_)) => Self::OpenTelemetry,
            Some(GoesTo::Extension { id, .. }) => Self::Extension(*id),
        }
    }

    fn needs(self, is_signed_in: impl Fn(ExtensionId) -> bool) -> Needs {
        match self {
            Self::Off => Needs::Nothing,
            Self::OpenTelemetry => Needs::Address,
            Self::Extension(id) if is_signed_in(id) => Needs::ItsSettings(id),
            Self::Extension(id) => Needs::SignIn(id),
        }
    }
}

impl Unsent {
    fn known(&self, now: Option<GoesTo>) -> Option<GoesTo> {
        now.filter(|now| self.ended.as_ref() != Some(&now.mark()))
    }

    fn chosen(&self, now: Option<&GoesTo>) -> To {
        self.chose.unwrap_or_else(|| To::now(now))
    }

    fn follow(&mut self, now: Option<&GoesTo>, is_on: impl Fn(ExtensionId) -> bool) {
        let is_over = |chose: &mut To| match chose {
            To::Extension(id) if !is_on(*id) => true,
            chose => *chose == To::now(now),
        };
        self.chose.take_if(is_over);
        if self.tested != now.map(GoesTo::mark) {
            self.test = None;
        }
    }
}

fn says(needs: Needs, chosen: To, now: Option<&GoesTo>, trouble: Option<&str>) -> String {
    let place = now.map(|now| match now {
        GoesTo::Yours(its) => its.to.host().unwrap_or_default(),
        GoesTo::Extension { its, .. } => its.label.clone(),
    });
    let is_in_sight = chosen == To::now(now) && !matches!(needs, Needs::SignIn(_));
    let still = place.map(|place| format!("Threads still go to {place}."));
    let still = still.filter(|_| !is_in_sight);
    match (still, trouble.map(sentence)) {
        (Some(still), Some(why)) => format!("{still} {why}"),
        (Some(says), None) | (None, Some(says)) => says,
        (None, None) if is_in_sight => WHAT_IS_SENT.to_owned(),
        (None, None) => "Nothing is sent yet.".to_owned(),
    }
}

fn note(sign_in: Option<&SignIn>, is_on: bool) -> &'static str {
    let wants = sign_in.and_then(|it| Some((it.wants_sign_in?, it.way_in.acts.is_empty())));
    match wants {
        Some((_, true)) => "Can't sign in",
        Some((words, false)) => words,
        None if is_on => "",
        None => "Turned off",
    }
}

fn asked_in_general(it: SignIn, brings_tools: bool) -> SignIn {
    if !it.was_never_signed_in || it.way_in.acts.is_empty() {
        return it;
    }
    let mut it = it;
    it.way_in.needs_you = false;
    if it.way_in.about.is_empty() && brings_tools {
        it.way_in.about = format!("Your agents get {}'s tools too.", it.name);
    }
    it
}

fn typed_before(to: &ExportTo) -> (&str, Option<&str>) {
    match to {
        ExportTo::Sentry { dsn } => (dsn, None),
        ExportTo::OpenTelemetry { address, header } => (address, header.as_deref()),
        ExportTo::Unknown => ("", None),
    }
}

impl Header {
    fn read(typed: &str) -> Self {
        let (name, key) = typed.split_once(':').unwrap_or((typed, ""));
        let (name, key) = (name.trim(), key.trim());
        let is_new = !key.is_empty() && key != HIDDEN;
        Self {
            name: (!name.is_empty()).then(|| name.to_owned()),
            key: is_new.then(|| Hidden(key.to_owned())),
        }
    }

    fn shown(name: Option<&str>) -> String {
        name.map_or_else(String::new, |name| format!("{name}: {HIDDEN}"))
    }
}

impl Draft {
    fn asks(&self, now: Option<&ExportTo>) -> Option<SetExport> {
        let (had, header) = now.map_or(("", None), typed_before);
        let address = self.address.as_deref().unwrap_or(had);
        let Header { name, key } = self.header.clone().unwrap_or(Header {
            name: header.map(str::to_owned),
            key: None,
        });
        (!address.is_empty()).then(|| {
            let to = ExportTo::typed(address, name.as_deref());
            let key = key.filter(|_| to.header().is_some());
            SetExport { to, key }
        })
    }
}

impl Shell {
    fn your_threads_go_to(&self, cx: &App) -> Option<GoesTo> {
        let now = self.hub.read(cx).index.state.threads_go_to();
        self.fields.your_threads.known(now)
    }

    pub fn where_threads_went(&self, cx: &App) -> Option<String> {
        Some(self.your_threads_go_to(cx)?.mark())
    }

    fn you_typed(&self, cx: &App) -> Option<ExportTo> {
        match self.your_threads_go_to(cx)? {
            GoesTo::Yours(export) => Some(export.to),
            GoesTo::Extension { .. } => None,
        }
    }

    pub fn your_threads_changed(&mut self, cx: &App) {
        let now = self.your_threads_go_to(cx);
        let state = &self.hub.read(cx).index.state;
        let is_on = |id: ExtensionId| state.has_on(id.as_str());
        self.fields.your_threads.follow(now.as_ref(), is_on);
    }

    fn what_your_threads_need(&self, cx: &App) -> Needs {
        let index = &self.hub.read(cx).index;
        let now = self.your_threads_go_to(cx);
        let chosen = self.fields.your_threads.chosen(now.as_ref());
        chosen.needs(|id| connectors::is_signed_in(index, id))
    }

    pub fn picks_where_threads_go(&self, cx: &App) -> Option<ExtensionId> {
        match self.what_your_threads_need(cx) {
            Needs::ItsSettings(id) => Some(id),
            _ => None,
        }
    }

    fn that_send_threads(&self, chosen: To, cx: &App) -> Vec<(ExtensionId, Listed)> {
        let kept = &self.hub.read(cx).index.state.extensions;
        let all = self.listed_extensions(cx).into_iter();
        let all = all.filter_map(|it| {
            let id: ExtensionId = it.id.parse().ok()?;
            let sends = ours_in(&kept.get(&it.id)?.manifest).ok()?.sends_threads;
            let works = it.stands == Stands::Works || chosen == To::Extension(id);
            (sends && works).then_some((id, it))
        });
        all.collect()
    }

    fn lines_of_your_threads(&self, chosen: To, cx: &App) -> Vec<Line> {
        let index = &self.hub.read(cx).index;
        let line = |to: To, icon: &str, name: &str| Line {
            icon: Some(ui::known_icon(icon)),
            on: chosen == to,
            ..Line::new(name, move |shell, window, cx| shell.sends(to, window, cx))
        };
        let its = self.that_send_threads(chosen, cx).into_iter();
        let its = its.map(|(id, it)| {
            let sign_in = connectors::row_of(index, id.into());
            let is_on = index.state.has_on(id.as_str());
            Line {
                right: note(sign_in.as_ref(), is_on).to_owned(),
                is_experimental: it.is_experimental,
                ..line(To::Extension(id), &it.icon, &it.name)
            }
        });
        let off = line(To::Off, "ban", "Off");
        let yours = line(To::OpenTelemetry, "send", "OpenTelemetry");
        [off].into_iter().chain(its).chain([yours]).collect()
    }

    fn pick_of_your_threads(&self, chosen: To, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut lines = self.lines_of_your_threads(chosen, cx).into_iter();
        let line = lines.find(|line| line.on);
        let (words, icon) = line.map_or_else(Default::default, |line| (line.title, line.icon));
        let icon = icon.filter(|_| chosen != To::Off).map(|icon| {
            let icon = ui::icon(icon).size(px(14.)).text_color(look(cx).quiet);
            icon.into_any_element()
        });
        ui::select(SENDS_THREADS, icon, words.clone(), &self.spots, cx)
            .aria_label(format!("Send threads to: {words}"))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu(SENDS_THREADS);
                let lines = shell.lines_of_your_threads(chosen, cx);
                shell.show_menu_of(SENDS_THREADS, at, lines, window, cx);
            }))
    }

    fn sign_in_of_your_threads(
        &self,
        id: ExtensionId,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let index = &self.hub.read(cx).index;
        let it = connectors::row_of(index, id.into())?;
        let kept = index.state.extensions.get(id.as_str())?;
        let it = asked_in_general(it, kept.service.is_some());
        Some(self.way_in_row(&it, cx))
    }

    pub(super) fn render_your_threads(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = self.your_threads_go_to(cx);
        let chosen = self.fields.your_threads.chosen(now.as_ref());
        let needs = self.what_your_threads_need(cx);
        let doing = &self.hub.read(cx).index.work;
        let doing = doing.get(&Key::new(Kind::Exports, ""));
        let trouble = doing.and_then(|doing| doing.trouble.as_deref());
        let to = Row::new("Send threads to")
            .detail(says(needs, chosen, now.as_ref(), trouble))
            .refused(trouble.is_some())
            .control(self.pick_of_your_threads(chosen, cx));
        let mut rows = vec![self.habitat_row(HabitatOf::Everything, cx), to.render(cx)];
        match needs {
            Needs::Nothing => {}
            Needs::SignIn(id) => rows.extend(self.sign_in_of_your_threads(id, cx)),
            Needs::ItsSettings(id) => rows.extend(self.its_view_in_rows(id, window, cx)),
            Needs::Address => {
                let to = self.you_typed(cx);
                let (address, header) = to.as_ref().map_or(("", None), typed_before);
                let address = self.export_field(Typed::Address, address, window, cx);
                rows.push(address.render(cx));
                if !matches!(to, Some(ExportTo::Sentry { .. })) {
                    let header = Header::shown(header);
                    let header = self.export_field(Typed::Header, &header, window, cx);
                    rows.push(header.render(cx));
                }
            }
        }
        if now.is_some() && chosen == To::now(now.as_ref()) {
            rows.push(self.export_test_row(cx).render(cx));
        }
        section("Your threads", rows)
    }

    fn export_field(
        &mut self,
        typed: Typed,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Row {
        let (key, name, placeholder, usual) = match typed {
            Typed::Address => (
                "export-address",
                "Address",
                "http://localhost:4318",
                "Or a DSN, for a Sentry of your own.",
            ),
            Typed::Header => (
                "export-header",
                "Header",
                "Authorization: key",
                "Only if it needs a key.",
            ),
        };
        let refused = self.fields.your_threads.refused.as_ref();
        let refused = refused.filter(|(its, _)| *its == typed);
        let refused = refused.map(|(_, why)| sentence(why));
        let usual = if value.is_empty() { usual } else { "" };
        let row = Row::new(name)
            .refused(refused.is_some())
            .detail(refused.clone().unwrap_or_else(|| usual.to_owned()));
        let save = move |shell: &mut Self, now: String, cx: &mut Context<Self>| {
            shell.typed_export(typed, now, cx);
        };
        let field = self.saved_field(key, value, placeholder, save, window, cx);
        self.field_row(
            row,
            refused.is_none().then_some(key),
            field,
            true,
            window,
            cx,
        )
    }

    fn typed_export(&mut self, typed: Typed, now: String, cx: &mut Context<Self>) {
        let had = self.you_typed(cx);
        let unsent = &mut self.fields.your_threads;
        unsent.refused = None;
        unsent.test = None;
        let asks = match typed {
            Typed::Address => {
                unsent.draft.address = Some(now);
                unsent.draft.asks(had.as_ref())
            }
            Typed::Header => {
                unsent.draft.header = Some(Header::read(&now));
                unsent.draft.asks(had.as_ref())
            }
        };
        let Some(asks) = asks else {
            if had.is_some() && typed != Typed::Header {
                self.change(RemoveExport::default(), cx);
            }
            return;
        };
        let Some(link) = self.link(cx) else { return };
        let asked = link.ask(asks);
        cx.spawn(async move |shell, cx| {
            let answer = asked.await;
            let _ = shell.update(cx, |shell, cx| {
                let why = answer.map_err(|error| shell.hub.read(cx).why(&error));
                let unsent = &mut shell.fields.your_threads;
                match why {
                    Ok(()) => unsent.draft = Draft::default(),
                    Err(why) => unsent.refused = Some((typed, why)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn sends(&mut self, to: To, window: &mut Window, cx: &mut Context<Self>) {
        let now = To::now(self.your_threads_go_to(cx).as_ref());
        let state = &self.hub.read(cx).index.state;
        let is_off = |id: ExtensionId| !state.has_on(id.as_str());
        let turns_on = match to {
            To::Extension(id) if is_off(id) => Some(id),
            _ => None,
        };
        let has_picked = turns_on.is_some_and(|id| state.destinations.contains_key(&id));
        self.fields.your_threads = Unsent {
            chose: (to != now && to != To::Off).then_some(to),
            ..Unsent::default()
        };
        if to == To::Off || has_picked {
            self.change(RemoveExport::default(), cx);
        }
        if let Some(id) = turns_on {
            let extension = id.to_string();
            self.change(
                Change::TurnExtension {
                    extension,
                    on: true,
                },
                cx,
            );
        }
        self.its_view_changed(window, cx);
        cx.notify();
    }

    pub fn threads_go_nowhere_now(
        &mut self,
        ended: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.fields.your_threads = Unsent {
            ended,
            ..Unsent::default()
        };
        self.its_view_changed(window, cx);
        cx.notify();
    }

    fn export_test_row(&self, cx: &mut Context<Self>) -> Row {
        let test = self.fields.your_threads.test.as_ref();
        let sending = matches!(test, Some(TestReport::Sending));
        let words = match test {
            None => String::new(),
            Some(TestReport::Sending) => "Sending".into(),
            Some(TestReport::Done(words)) => words.clone(),
        };
        let button = ui::button("test-export", "Send a test", Weight::Plain, cx)
            .when(sending, |button| button.opacity(0.5))
            .children(names::off(sending))
            .on_click(cx.listener(|shell, _, window, cx| shell.tests_export(window, cx)));
        Row::new("Check that it works")
            .detail(words)
            .control(button)
    }

    fn tests_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let goes_to = self.your_threads_go_to(cx);
        let unsent = &mut self.fields.your_threads;
        if matches!(unsent.test, Some(TestReport::Sending)) {
            return;
        }
        unsent.tested = goes_to.as_ref().map(GoesTo::mark);
        unsent.test = Some(TestReport::Sending);
        cx.notify();
        let Some(link) = self.link(cx) else { return };
        let asked = link.ask(TryExport {});
        self.ask_either(asked, window, cx, |shell, answer, _, _| {
            if let Some(test @ TestReport::Sending) = &mut shell.fields.your_threads.test {
                *test = TestReport::Done(match answer {
                    Ok(()) => format!("Arrived at {}.", words::clock(meh_client::now_ms())),
                    Err(why) => sentence(&why),
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{
            Index,
            connectors::{self as api, ConnectorState},
        },
        shared::{Destination, Export},
    };
    use meh_proto::extension::{Kept, Package};
    use serde_json::json;
    use std::prelude::v1::test;

    fn header(name: &str, key: Option<&str>) -> Header {
        Header {
            name: Some(name.into()),
            key: key.map(|key| Hidden(key.into())),
        }
    }

    #[test]
    fn a_header_is_typed_with_its_key_and_shown_without() {
        let read = Header::read;
        assert_eq!(read("X-Team: a:b "), header("X-Team", Some("a:b")));
        assert_eq!(read("X-Team"), header("X-Team", None));
        let shown = Header::shown(Some("X-Team"));
        assert_eq!(read(&shown), header("X-Team", None), "it keeps its key");
        assert_eq!(read(""), Header::default());
        assert_eq!(Header::shown(None), "");
    }

    #[test]
    fn whats_typed_waits_until_there_is_an_address_to_send_to() {
        let mut draft = Draft {
            address: None,
            header: Some(header("X-Team", Some("hush"))),
        };
        assert_eq!(draft.asks(None), None);
        draft.address = Some("https://a.dev".into());
        let to = |address: &str, header: Option<&str>| ExportTo::OpenTelemetry {
            address: address.into(),
            header: header.map(Into::into),
        };
        let asks = draft.asks(None).unwrap();
        assert_eq!(asks.to, to("https://a.dev", Some("X-Team")));
        assert_eq!(asks.key, Some(Hidden("hush".into())));
        let only_the_address = Draft {
            address: Some("https://b.dev".into()),
            header: None,
        };
        let asks = only_the_address.asks(Some(&asks.to)).unwrap();
        assert_eq!(asks.to, to("https://b.dev", Some("X-Team")));
        assert_eq!(asks.key, None);
    }

    #[test]
    fn a_dsn_goes_where_the_address_does_and_needs_no_header() {
        let dsn = "https://key@sentry.lan/42";
        let to = ExportTo::Sentry { dsn: dsn.into() };
        let draft = Draft {
            address: Some(dsn.into()),
            header: Some(header("X-Team", Some("hush"))),
        };
        let asks = draft.asks(None).unwrap();
        assert_eq!((&asks.to, asks.key), (&to, None));
        assert_eq!(typed_before(&to), (dsn, None));
    }

    fn acme() -> ExtensionId {
        "acme".parse().unwrap()
    }

    fn to_a_collector() -> GoesTo {
        GoesTo::Yours(Export {
            to: ExportTo::typed("http://collector.lan:4318", None),
            since_ms: 1,
        })
    }

    fn to_the_shop() -> GoesTo {
        GoesTo::Extension {
            id: acme(),
            its: Destination {
                installation: None,
                signed_in_ms: 1,
                label: "acme/shop".into(),
                value: json!(null),
                dsn: "https://key@o1.ingest.acme.dev/42".into(),
                since_ms: 2,
            },
            on_since_ms: 0,
        }
    }

    #[test]
    fn whats_chosen_is_where_they_go_until_you_choose_another() {
        let (shop, collector) = (to_the_shop(), to_a_collector());
        let mut unsent = Unsent::default();
        assert_eq!(unsent.chosen(None), To::Off);
        assert_eq!(unsent.chosen(Some(&collector)), To::OpenTelemetry);
        assert_eq!(unsent.chosen(Some(&shop)), To::Extension(acme()));
        unsent.chose = Some(To::Extension(acme()));
        assert_eq!(unsent.chosen(Some(&collector)), To::Extension(acme()));
    }

    #[test]
    fn a_choice_is_over_once_it_came_true_or_its_extension_is_off() {
        let left = |now: Option<&GoesTo>, is_on: bool| {
            let mut unsent = Unsent {
                chose: Some(To::Extension(acme())),
                ..Unsent::default()
            };
            unsent.follow(now, |_| is_on);
            unsent.chose
        };
        let chose = Some(To::Extension(acme()));
        assert_eq!(left(None, true), chose);
        assert_eq!(left(Some(&to_a_collector()), true), chose);
        assert_eq!(left(Some(&to_the_shop()), true), None);
        assert_eq!(left(None, false), None);
    }

    #[test]
    fn whats_ended_is_gone_before_the_gateway_says_it_too_but_nothing_newer_is() {
        let (shop, collector) = (to_the_shop(), to_a_collector());
        let unsent = Unsent {
            ended: Some(shop.mark()),
            ..Unsent::default()
        };
        assert_eq!(unsent.known(Some(shop.clone())), None);
        assert_eq!(unsent.known(Some(collector.clone())), Some(collector));
        assert_eq!(Unsent::default().known(Some(shop.clone())), Some(shop));
    }

    #[test]
    fn a_test_counts_only_for_where_it_went() {
        let (shop, collector) = (to_the_shop(), to_a_collector());
        let mut unsent = Unsent {
            test: Some(TestReport::Sending),
            tested: Some(shop.mark()),
            ..Unsent::default()
        };
        unsent.follow(Some(&shop), |_| true);
        assert!(unsent.test.is_some());
        unsent.follow(Some(&collector), |_| true);
        assert!(unsent.test.is_none());
    }

    #[test]
    fn an_extension_needs_a_sign_in_and_then_its_settings() {
        let needs = |to: To, signed_in: bool| to.needs(|_| signed_in);
        let its = To::Extension(acme());
        assert_eq!(needs(its, false), Needs::SignIn(acme()));
        assert_eq!(needs(its, true), Needs::ItsSettings(acme()));
        assert_eq!(needs(To::OpenTelemetry, false), Needs::Address);
        assert_eq!(needs(To::Off, true), Needs::Nothing);
    }

    #[test]
    fn it_says_nothing_is_sent_only_when_thats_so() {
        let (shop, collector) = (to_the_shop(), to_a_collector());
        let its = To::Extension(acme());
        let say = |chosen: To, signed_in: bool, now: Option<&GoesTo>| {
            says(chosen.needs(|_| signed_in), chosen, now, None)
        };
        let nothing = "Nothing is sent yet.";
        assert_eq!(say(To::Off, false, None), WHAT_IS_SENT);
        assert_eq!(say(its, false, None), nothing);
        assert_eq!(say(its, true, None), nothing);
        assert_eq!(say(To::OpenTelemetry, false, None), nothing);
        let to_the_collector = "Threads still go to collector.lan.";
        assert_eq!(say(its, false, Some(&collector)), to_the_collector);
        assert_eq!(say(its, true, Some(&collector)), to_the_collector);
        let still = "Threads still go to acme/shop.";
        assert_eq!(say(To::OpenTelemetry, true, Some(&shop)), still);
        assert_eq!(say(its, false, Some(&shop)), still, "its sign-in expired");
        assert_eq!(say(its, true, Some(&shop)), WHAT_IS_SENT);
        assert_eq!(
            say(To::OpenTelemetry, false, Some(&collector)),
            WHAT_IS_SENT
        );
    }

    #[test]
    fn why_it_couldnt_send_comes_after_where_it_still_goes() {
        let (its, shop) = (To::Extension(acme()), to_the_shop());
        let why = Some("couldn't reach o1.ingest.acme.dev");
        let sentence = "Couldn't reach o1.ingest.acme.dev.";
        let here = says(Needs::ItsSettings(acme()), its, Some(&shop), why);
        assert_eq!(here, sentence);
        let elsewhere = says(Needs::Address, To::OpenTelemetry, Some(&shop), why);
        let still = "Threads still go to acme/shop.";
        assert_eq!(elsewhere, format!("{still} {sentence}"));
    }

    fn sign_in(is: api::WayIn, client: &str) -> SignIn {
        let ours = json!({
            "api": 2, "name": "Acme", "icon": "box", "settings": true, "sends_threads": true,
            "account": {
                "authorize": "https://acme.dev/authorize",
                "token": "https://acme.dev/token",
                "client": client,
                "scopes": ["read"],
                "hosts": {"acme.dev": "Bearer"},
            },
        });
        let manifest = json!({"name": "acme", "extensions": {"tools.meh": ours}});
        let kept = Kept::without_files(&Package::new(manifest.to_string(), ""));
        let mut index = Index::default();
        index.state.extensions.insert("acme".into(), kept);
        let state = ConnectorState {
            way_in: is,
            ..ConnectorState::default()
        };
        index.services.insert("acme".into(), state);
        connectors::row_of(&index, acme().into()).unwrap()
    }

    #[test]
    fn the_list_says_what_keeps_an_extension_from_being_used() {
        let since_ms = None;
        let who = None;
        let signed_in = sign_in(api::WayIn::SignedIn { who, since_ms }, "c1");
        assert_eq!(note(Some(&signed_in), true), "");
        assert_eq!(note(Some(&signed_in), false), "Turned off");
        let not_yet = sign_in(api::WayIn::NotSignedIn, "c1");
        assert_eq!(note(Some(&not_yet), false), "Not signed in");
        let cant = sign_in(api::WayIn::NotSignedIn, "");
        assert_eq!(note(Some(&cant), true), "Can't sign in");
    }

    #[test]
    fn signing_in_here_says_what_else_you_get_only_if_you_can() {
        let about = |it: SignIn, brings_tools: bool| {
            let it = asked_in_general(it, brings_tools);
            (it.way_in.about, it.way_in.needs_you)
        };
        let not_yet = || sign_in(api::WayIn::NotSignedIn, "c1");
        let tools = "Your agents get Acme's tools too.".to_owned();
        assert_eq!(about(not_yet(), true), (tools, false));
        assert_eq!(about(not_yet(), false), (String::new(), false));
        let cant = sign_in(api::WayIn::NotSignedIn, "");
        assert_eq!(about(cant, true), (String::new(), false));
        let who = Some("dana".to_owned());
        let expired = sign_in(api::WayIn::Expired { who }, "c1");
        assert_eq!(about(expired, true), ("dana".to_owned(), true));
    }
}
