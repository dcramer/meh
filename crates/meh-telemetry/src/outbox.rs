use crate::{Ours, Receiver, Setting, clean, developing::Developing, shape};
use sentry::{Envelope, Transport, types::Dsn};
use serde_json::{Value, json};
use std::{
    sync::{Arc, OnceLock, RwLock},
    time::{Duration, SystemTime},
};

static OUTBOX: OnceLock<Arc<Outbox>> = OnceLock::new();

pub(crate) const NOWHERE: &str = "https://meh@localhost/0";

#[derive(Default)]
pub(crate) struct Outbox {
    to: RwLock<Option<To>>,
    setting: RwLock<Setting>,
    developing: Developing,
}

struct To {
    receiver: Receiver,
    transport: Arc<dyn Transport>,
}

pub fn follow(setting: &Setting) {
    if let Some(outbox) = OUTBOX.get() {
        outbox.follow(setting);
    }
}

pub fn follow_ours(ours: Ours) {
    ours.follow();
    if let Some(outbox) = OUTBOX.get() {
        let setting = outbox.setting.read().map(|setting| setting.clone());
        outbox.follow(&setting.unwrap_or_default());
    }
}

pub fn is_on() -> bool {
    receiver().is_some() || is_developing()
}

pub fn content() -> bool {
    #[cfg(any(test, feature = "test"))]
    if let Some(content) = crate::testing::content() {
        return content;
    }
    receiver().is_some_and(|receiver| receiver.is_full()) || is_developing()
}

fn is_developing() -> bool {
    let outbox = OUTBOX.get();
    outbox.is_some_and(|outbox| outbox.developing.to().is_some())
}

pub(crate) fn receiver() -> Option<Receiver> {
    let to = OUTBOX.get()?.to.read().ok()?;
    to.as_ref().map(|to| to.receiver.clone())
}

impl Outbox {
    pub fn open() -> Arc<Self> {
        let outbox = Arc::<Self>::default();
        let _ = OUTBOX.set(outbox.clone());
        outbox
    }

    fn follow(&self, setting: &Setting) {
        let receiver = setting.receiver();
        if let Ok(mut held) = self.setting.write() {
            held.clone_from(setting);
        }
        let Ok(mut to) = self.to.write() else { return };
        if to.as_ref().map(|to| &to.receiver) == receiver.as_ref() {
            return;
        }
        let before = to.take();
        *to = receiver.and_then(|receiver| {
            let transport = receiver.transport()?;
            Some(To {
                receiver,
                transport,
            })
        });
        drop(to);
        std::thread::spawn(move || drop(before));
    }
}

impl Transport for Outbox {
    fn send_envelope(&self, envelope: Envelope) {
        if let Some((receiver, transport)) = self.developing.to()
            && let Some(envelope) = packed(&envelope, &receiver, Reader::Developer)
        {
            transport.send_envelope(envelope);
        }
        let Ok(to) = self.to.read() else { return };
        let Some(to) = to.as_ref() else { return };
        if let Some(envelope) = packed(&envelope, &to.receiver, Reader::Anybody) {
            to.transport.send_envelope(envelope);
        }
    }

    fn flush(&self, timeout: Duration) -> bool {
        let transport = self.to.read().ok().and_then(|to| {
            let to = to.as_ref()?;
            Some(to.transport.clone())
        });
        let developing = self.developing.to().map(|(_, transport)| transport);
        let all = transport.into_iter().chain(developing);
        let unsent = all.filter(|transport| !transport.flush(timeout)).count();
        unsent == 0
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Reader {
    Anybody,
    Developer,
}

fn packed(envelope: &Envelope, receiver: &Receiver, reader: Reader) -> Option<Envelope> {
    let bytes = repacked(envelope, receiver, reader)?;
    Envelope::from_bytes_raw(bytes).ok()
}

pub(crate) fn repacked(
    envelope: &Envelope,
    receiver: &Receiver,
    reader: Reader,
) -> Option<Vec<u8>> {
    let mut written = vec![];
    envelope.to_writer(&mut written).ok()?;
    let text = String::from_utf8(written).ok()?;
    let mut lines = text.lines();
    let mut about: Value = serde_json::from_str(lines.next()?).ok()?;
    address(&mut about, receiver.dsn());
    let mut out = about.to_string();
    let mut left = false;
    while let (Some(head), Some(body)) = (lines.next(), lines.next()) {
        let mut head: Value = serde_json::from_str(head).ok()?;
        let mut body: Value = serde_json::from_str(body).ok()?;
        let kind = head["type"].as_str()?.to_owned();
        if kind == "transaction" {
            shape::complete(&mut body);
            if reader == Reader::Anybody && !shape::is_worth_telling(&mut body) {
                continue;
            }
        }
        let body = if receiver.is_full() {
            if kind == "log" && reader == Reader::Anybody {
                continue;
            }
            let mut body = body;
            let without = match reader {
                Reader::Anybody => clean::without_keys,
                Reader::Developer => clean::without_known_keys,
            };
            clean::keys_out(&mut body, without);
            body
        } else {
            let Some(body) = clean::item(&kind, body) else {
                continue;
            };
            body
        };
        let mut body = body;
        if let Some(install) = receiver.install() {
            match kind.as_str() {
                "event" | "transaction" => body["user"] = json!({ "id": install }),
                "session" => body["did"] = json!(install),
                _ => {}
            }
        }
        let body = body.to_string();
        if head.get("length").is_some() {
            head["length"] = body.len().into();
        }
        for line in [head.to_string(), body] {
            out.push('\n');
            out.push_str(&line);
        }
        left = true;
    }
    out.push('\n');
    left.then(|| out.into_bytes())
}

fn address(about: &mut Value, dsn: &Dsn) {
    let Some(about) = about.as_object_mut() else {
        return;
    };
    about.remove("dsn");
    if let Some(trace) = about.get_mut("trace").and_then(Value::as_object_mut) {
        trace.insert("public_key".into(), dsn.public_key().into());
        trace.remove("transaction");
        trace.remove("user_id");
    }
}

pub async fn test() -> Result<(), String> {
    let receiver = receiver().ok_or("Diagnostics are off")?;
    let event = sentry::protocol::Event {
        message: Some("A test report from meh".to_owned()),
        level: sentry::Level::Info,
        release: Some(crate::release().into()),
        ..Default::default()
    };
    let body =
        repacked(&event.into(), &receiver, Reader::Anybody).ok_or("Couldn't write the report")?;
    let dsn = receiver.dsn();
    let client = reqwest::Client::builder();
    let client = if receiver.is_here() {
        client.no_proxy()
    } else {
        client
    };
    let sent = client
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|error| error.to_string())?
        .post(dsn.envelope_api_url())
        .header("x-sentry-auth", dsn.to_auth(Some("meh")).to_string())
        .header("content-type", "application/x-sentry-envelope")
        .body(body)
        .send()
        .await;
    match sent {
        Ok(answer) if answer.status().is_success() => Ok(()),
        Ok(answer) => Err(format!(
            "{} answered {}",
            receiver.place(),
            answer.status().as_u16()
        )),
        Err(error) if error.is_timeout() => Err(format!("{} didn't answer", receiver.place())),
        Err(_) => Err(format!("Couldn't reach {}", receiver.place())),
    }
}

pub(crate) fn began() -> SystemTime {
    static BEGAN: OnceLock<SystemTime> = OnceLock::new();
    *BEGAN.get_or_init(SystemTime::now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Uuid;
    use sentry::protocol::{Breadcrumb, Event};

    fn sent(receiver: &Receiver) -> String {
        let event = Event {
            message: Some("couldn't read /home/dana/plan.md with sk-ant-REDACTED".into()),
            breadcrumbs: vec![Breadcrumb::default()].into(),
            ..Event::default()
        };
        String::from_utf8(repacked(&event.into(), receiver, Reader::Anybody).unwrap()).unwrap()
    }

    fn receiver(full: bool) -> Receiver {
        let setting = Setting {
            share: true,
            dsn: Some("https://key@example.com/7".into()),
            full,
            install: Some(Uuid::from_u128(7)),
        };
        setting.receiver().unwrap()
    }

    #[test]
    fn a_report_is_cleaned_before_it_leaves() {
        let text = sent(&receiver(false));
        assert!(text.contains("couldn't read ~/… with [key]"), "{text}");
        assert!(!text.contains("breadcrumbs"));
        let text = sent(&receiver(true));
        assert!(text.contains("/home/dana/plan.md with [key]"), "{text}");
        assert!(text.contains("breadcrumbs"));
    }

    #[test]
    fn everything_from_one_install_says_so_and_nothing_else_about_whose_it_is() {
        let mut event = Event::default();
        let secret = sentry::User {
            email: Some("dana@example.com".into()),
            ..sentry::User::default()
        };
        event.user = Some(secret);
        let id = "00000000-0000-0000-0000-000000000007";
        for full in [false, true] {
            let bytes = repacked(&event.clone().into(), &receiver(full), Reader::Anybody);
            let bytes = bytes.unwrap();
            let sent = Envelope::from_slice(&bytes).unwrap();
            let user = sent.event().unwrap().user.clone().unwrap();
            let expected = sentry::User {
                id: Some(id.into()),
                ..sentry::User::default()
            };
            assert_eq!(user, expected);
        }
    }

    #[test]
    fn a_cleaned_envelope_is_still_one_that_sentry_reads() {
        let receiver = receiver(false);
        let event = Event {
            message: Some("couldn't read /home/dana/plan.md".into()),
            ..Event::default()
        };
        let bytes = repacked(&event.into(), &receiver, Reader::Anybody).unwrap();
        let read = Envelope::from_slice(&bytes).unwrap();
        let message = read.event().unwrap().message.as_deref();
        assert_eq!(message, Some("couldn't read ~/…"));
    }

    #[test]
    fn the_log_only_goes_where_a_developer_looks() {
        let log = sentry::protocol::Log {
            level: sentry::protocol::LogLevel::Info,
            body: "claude: sk-ant-REDACTED".into(),
            trace_id: None,
            timestamp: SystemTime::now(),
            severity_number: None,
            attributes: sentry::protocol::Map::default(),
        };
        let envelope = Envelope::from(sentry::protocol::EnvelopeItem::ItemContainer(
            vec![log].into(),
        ));
        for full in [false, true] {
            assert_eq!(repacked(&envelope, &receiver(full), Reader::Anybody), None);
        }
        let own = Receiver::own("http://key@localhost:8970/1").unwrap();
        let sent =
            String::from_utf8(repacked(&envelope, &own, Reader::Developer).unwrap()).unwrap();
        assert!(sent.contains("claude: [key]"), "{sent}");
    }

    #[test]
    fn saying_no_stops_it_at_once_and_yes_starts_it() {
        let outbox = Outbox::default();
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let on = || outbox.to.read().unwrap().is_some();
        let mut setting = Setting {
            share: true,
            dsn: Some("https://key@example.com/7".into()),
            full: false,
            install: None,
        };
        assert!(!on());
        outbox.follow(&setting);
        assert!(on());
        setting.share = false;
        outbox.follow(&setting);
        assert!(!on());
    }
}
