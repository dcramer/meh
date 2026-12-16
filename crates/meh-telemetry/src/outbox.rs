//! The one way out. Everything meh reports about itself comes through here, and is
//! dropped, cleaned or sent, depending on what's set at that moment (DG1, DG3).

use crate::{Environment, Receiver, Setting, clean};
use sentry::{Envelope, Transport, types::Dsn};
use serde_json::Value;
use std::{
    sync::{Arc, OnceLock, RwLock},
    time::{Duration, SystemTime},
};

static OUTBOX: OnceLock<Arc<Outbox>> = OnceLock::new();

/// Sentry's client wants one address for good. This is what it gets, and the real one is
/// put in here.
pub(crate) const NOWHERE: &str = "https://meh@localhost/0";

pub(crate) struct Outbox {
    environment: Environment,
    saved: Option<String>,
    to: RwLock<Option<To>>,
}

struct To {
    receiver: Receiver,
    transport: Arc<dyn Transport>,
}

/// Follow what everybody's setting says from now on, unless this computer has its own.
pub fn follow(setting: &Setting) {
    if let Some(outbox) = OUTBOX.get() {
        outbox.follow(setting);
    }
}

/// Where this computer reports to when it has a setting of its own, for people (DG6).
pub fn own_place() -> Option<String> {
    let outbox = OUTBOX.get()?;
    let own = outbox.environment.own(outbox.saved.as_deref())?;
    Some(own.map_or_else(|| "nowhere".to_owned(), |receiver| receiver.place()))
}

/// Whether anything is reported right now.
pub fn is_on() -> bool {
    receiver().is_some()
}

/// Whether what people and agents write may be recorded.
pub fn content() -> bool {
    #[cfg(any(test, feature = "test"))]
    if let Some(content) = crate::testing::content() {
        return content;
    }
    receiver().is_some_and(|receiver| receiver.is_full())
}

pub(crate) fn receiver() -> Option<Receiver> {
    let to = OUTBOX.get()?.to.read().ok()?;
    to.as_ref().map(|to| to.receiver.clone())
}

impl Outbox {
    /// There's one for as long as meh runs.
    pub fn open(environment: Environment, saved: Option<&str>) -> Arc<Self> {
        let outbox = Arc::new(Self {
            environment,
            saved: saved.map(str::to_owned),
            to: RwLock::default(),
        });
        outbox.follow(&Setting::default());
        let _ = OUTBOX.set(outbox.clone());
        outbox
    }

    fn follow(&self, setting: &Setting) {
        let receiver = self.environment.receiver(self.saved.as_deref(), setting);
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
        // It waits for what it was still sending.
        std::thread::spawn(move || drop(before));
    }
}

impl Transport for Outbox {
    fn send_envelope(&self, envelope: Envelope) {
        let Ok(to) = self.to.read() else { return };
        let Some(to) = to.as_ref() else { return };
        if let Some(envelope) = packed(&envelope, &to.receiver) {
            to.transport.send_envelope(envelope);
        }
    }

    fn flush(&self, timeout: Duration) -> bool {
        let transport = self.to.read().ok().and_then(|to| {
            let to = to.as_ref()?;
            Some(to.transport.clone())
        });
        transport.is_none_or(|transport| transport.flush(timeout))
    }
}

/// An envelope as this receiver may have it, or `None` if nothing is left of it.
fn packed(envelope: &Envelope, receiver: &Receiver) -> Option<Envelope> {
    let bytes = repacked(envelope, receiver)?;
    Envelope::from_bytes_raw(bytes).ok()
}

/// An envelope is a line about all of it, and then two for each thing in it: what kind it
/// is, and the thing itself.
fn repacked(envelope: &Envelope, receiver: &Receiver) -> Option<Vec<u8>> {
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
        let body: Value = serde_json::from_str(body).ok()?;
        let kind = head["type"].as_str()?.to_owned();
        let body = if receiver.is_full() {
            // Logs stay on this computer whatever happens. They're in mehd's log.
            if kind == "log" && !receiver.is_here() {
                continue;
            }
            let mut body = body;
            clean::keys_out(&mut body);
            body
        } else {
            let Some(body) = clean::item(&kind, body) else {
                continue;
            };
            body
        };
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

/// The client wrote its own idea of where this goes, which is nowhere.
fn address(about: &mut Value, dsn: &Dsn) {
    let Some(about) = about.as_object_mut() else {
        return;
    };
    about.remove("dsn");
    if let Some(trace) = about.get_mut("trace").and_then(Value::as_object_mut) {
        trace.insert("public_key".into(), dsn.public_key().into());
        // Said again in the trace itself, where it's cleaned.
        trace.remove("transaction");
        trace.remove("user_id");
    }
}

/// Send one report that says it's a test, and wait to hear that it arrived.
pub async fn test() -> Result<(), String> {
    let receiver = receiver().ok_or("Diagnostics are off")?;
    let event = sentry::protocol::Event {
        message: Some("A test report from meh".to_owned()),
        level: sentry::Level::Info,
        release: Some(crate::RELEASE.into()),
        ..Default::default()
    };
    let body = repacked(&event.into(), &receiver).ok_or("Couldn't write the report")?;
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

/// When this began, for how long it had been up when something went wrong.
pub(crate) fn began() -> SystemTime {
    static BEGAN: OnceLock<SystemTime> = OnceLock::new();
    *BEGAN.get_or_init(SystemTime::now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sentry::protocol::{Breadcrumb, Event};

    fn sent(receiver: &Receiver) -> String {
        let event = Event {
            message: Some("couldn't read /home/dana/plan.md with sk-ant-REDACTED".into()),
            breadcrumbs: vec![Breadcrumb::default()].into(),
            ..Event::default()
        };
        String::from_utf8(repacked(&event.into(), receiver).unwrap()).unwrap()
    }

    fn receiver(full: bool) -> Receiver {
        let setting = Setting {
            share: true,
            dsn: Some("https://key@example.com/7".into()),
            full,
        };
        Environment::nothing().receiver(None, &setting).unwrap()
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
    fn a_cleaned_envelope_is_still_one_that_sentry_reads() {
        let receiver = receiver(false);
        let event = Event {
            message: Some("couldn't read /home/dana/plan.md".into()),
            ..Event::default()
        };
        let bytes = repacked(&event.into(), &receiver).unwrap();
        let read = Envelope::from_slice(&bytes).unwrap();
        let message = read.event().unwrap().message.as_deref();
        assert_eq!(message, Some("couldn't read ~/…"));
    }

    #[test]
    fn saying_no_stops_it_at_once_and_yes_starts_it() {
        let outbox = Outbox {
            environment: Environment::nothing(),
            saved: None,
            to: RwLock::default(),
        };
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let on = || outbox.to.read().unwrap().is_some();
        let mut setting = Setting {
            share: true,
            dsn: Some("https://key@example.com/7".into()),
            full: false,
        };
        assert!(!on());
        outbox.follow(&setting);
        assert!(on());
        setting.share = false;
        outbox.follow(&setting);
        assert!(!on());
    }
}
