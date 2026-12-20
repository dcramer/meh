use super::TestReport;
use crate::{
    names,
    rows::{Row, section, segment, segments},
    shell::Shell,
    ui::{self, Weight, sentence},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::words;
use meh_link::{
    api::{
        Hidden,
        exports::{RemoveExport, SetExport, TryExport},
        work::{Key, Kind},
    },
    shared::ExportTo,
};

const HIDDEN: &str = "••••••••";

#[derive(Default)]
pub struct Unsent {
    chose: Option<To>,
    draft: Draft,
    refused: Option<(Typed, String)>,
    test: Option<TestReport>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum To {
    Off,
    Sentry,
    OpenTelemetry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Typed {
    Dsn,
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
    fn now(now: Option<&ExportTo>) -> Self {
        match now {
            None => Self::Off,
            Some(ExportTo::Sentry { .. }) => Self::Sentry,
            Some(ExportTo::OpenTelemetry { .. } | ExportTo::Unknown) => Self::OpenTelemetry,
        }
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
        let (had, header) = match now {
            Some(ExportTo::OpenTelemetry { address, header }) => (address.as_str(), header.clone()),
            _ => ("", None),
        };
        let address = self.address.as_deref().unwrap_or(had);
        let Header { name, key } = self.header.clone().unwrap_or(Header {
            name: header,
            key: None,
        });
        (!address.is_empty()).then(|| SetExport {
            to: ExportTo::OpenTelemetry {
                address: address.to_owned(),
                header: name,
            },
            key,
        })
    }
}

impl Shell {
    fn sends_to(&self, cx: &App) -> Option<ExportTo> {
        let export = self.hub.read(cx).index.state.export.as_ref();
        export.map(|export| export.to.clone())
    }

    pub(super) fn render_your_threads(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = self.sends_to(cx);
        let unsent = &self.fields.your_threads;
        let chosen = unsent.chose.unwrap_or_else(|| To::now(now.as_ref()));
        let choices = [
            (To::Off, "Off"),
            (To::Sentry, "Sentry"),
            (To::OpenTelemetry, "OpenTelemetry"),
        ];
        let choices = choices.map(|(to, name)| {
            segment(("sends-threads", to as usize), name, chosen == to, cx)
                .on_click(cx.listener(move |shell, _, window, cx| shell.sends(to, window, cx)))
        });
        let doing = &self.hub.read(cx).index.work;
        let doing = doing.get(&Key::new(Kind::Exports, ""));
        let trouble = doing.and_then(|doing| doing.trouble.as_deref());
        let detail = trouble.map_or_else(
            || {
                "All of each turn, once it's done: messages, commands and what they print."
                    .to_owned()
            },
            sentence,
        );
        let mut rows = vec![
            Row::new("Send threads to")
                .detail(detail)
                .refused(trouble.is_some())
                .control(segments(choices, cx)),
        ];
        match chosen {
            To::Off => {}
            To::Sentry => {
                let dsn = match &now {
                    Some(ExportTo::Sentry { dsn }) => dsn.clone(),
                    _ => String::new(),
                };
                rows.push(self.export_field(Typed::Dsn, &dsn, window, cx));
            }
            To::OpenTelemetry => {
                let (address, header) = match &now {
                    Some(ExportTo::OpenTelemetry { address, header }) => {
                        (address.clone(), Header::shown(header.as_deref()))
                    }
                    _ => (String::new(), String::new()),
                };
                rows.push(self.export_field(Typed::Address, &address, window, cx));
                rows.push(self.export_field(Typed::Header, &header, window, cx));
            }
        }
        if chosen != To::Off && chosen == To::now(now.as_ref()) {
            rows.push(self.export_test_row(cx));
        }
        let rows = rows.into_iter().enumerate();
        let rows = rows.map(|(at, row)| if at == 0 { row } else { row.nested() });
        section("Your threads", rows.map(|row| row.render(cx)))
    }

    fn export_field(
        &mut self,
        typed: Typed,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Row {
        let (key, name, placeholder, usual) = match typed {
            Typed::Dsn => (
                "export-dsn",
                "DSN",
                "https://key@o1.ingest.sentry.io/2",
                "Yours is in Sentry, under Client Keys.",
            ),
            Typed::Address => ("export-address", "Address", "http://localhost:4318", ""),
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
        let had = self.sends_to(cx);
        let unsent = &mut self.fields.your_threads;
        unsent.refused = None;
        unsent.test = None;
        let asks = match typed {
            Typed::Dsn => (!now.is_empty()).then_some(SetExport {
                to: ExportTo::Sentry { dsn: now },
                key: None,
            }),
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
                self.stops_sending(cx);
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
                    Ok(()) => {
                        unsent.draft = Draft::default();
                        unsent.chose = None;
                    }
                    Err(why) => unsent.refused = Some((typed, why)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn sends(&mut self, to: To, _: &mut Window, cx: &mut Context<Self>) {
        let now = To::now(self.sends_to(cx).as_ref());
        self.fields.your_threads = Unsent {
            chose: (to != now && to != To::Off).then_some(to),
            ..Unsent::default()
        };
        if to == To::Off && now != To::Off {
            self.stops_sending(cx);
        }
        cx.notify();
    }

    fn stops_sending(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let asked = link.ask(RemoveExport {});
        cx.spawn(async move |shell, cx| {
            let answer = asked.await;
            let _ = shell.update(cx, |shell, cx| {
                if let Err(error) = answer {
                    let why = shell.hub.read(cx).why(&error);
                    shell.failed("Couldn't stop sending threads", &why, cx);
                }
            });
        })
        .detach();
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
        let test = &mut self.fields.your_threads.test;
        if matches!(test, Some(TestReport::Sending)) {
            return;
        }
        *test = Some(TestReport::Sending);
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
}
