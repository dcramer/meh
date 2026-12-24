use crate::{Ours, Receiver, Setting, clean, developing::Developing, shape};
use sentry::{Envelope, Transport, types::Dsn};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, OnceLock, RwLock,
        mpsc::{self, Receiver as Receives},
    },
    time::{Duration, Instant, SystemTime},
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
    let to = OUTBOX.get().and_then(|outbox| outbox.to.read().ok());
    to.is_some_and(|to| to.is_some()) || content()
}

pub fn content() -> bool {
    #[cfg(any(test, feature = "test"))]
    if let Some(content) = crate::testing::content() {
        return content;
    }
    let outbox = OUTBOX.get();
    outbox.is_some_and(|outbox| outbox.developing.to().is_some())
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
        let opened = receiver.and_then(|receiver| {
            let transport = receiver.transport()?;
            Some(To {
                receiver,
                transport,
            })
        });
        let before = std::mem::replace(&mut *to, opened);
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
        if let Some(to) = &*to
            && let Some(envelope) = packed(&envelope, &to.receiver, Reader::Us)
        {
            to.transport.send_envelope(envelope);
        }
    }

    fn flush(&self, timeout: Duration) -> bool {
        let to = self.to.read().ok();
        let to = to.and_then(|to| to.as_ref().map(|to| to.transport.clone()));
        let developing = self.developing.to().map(|(_, transport)| transport);
        let all = to.into_iter().chain(developing);
        let all: Vec<_> = all.map(|transport| flushes(transport, timeout)).collect();
        let until = Instant::now() + timeout;
        let is_sent = |sent: Receives<bool>| {
            let left = until.saturating_duration_since(Instant::now());
            sent.recv_timeout(left).unwrap_or(false)
        };
        let unsent = all
            .into_iter()
            .filter_map(|sent| (!is_sent(sent)).then_some(()));
        unsent.count() == 0
    }
}

fn flushes(transport: Arc<dyn Transport>, timeout: Duration) -> Receives<bool> {
    let (tells, sent) = mpsc::channel();
    let flush = move || tells.send(transport.flush(timeout));
    let _ = std::thread::Builder::new().spawn(flush);
    sent
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Reader {
    Us,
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
        shape::complete(&kind, &mut body);
        let is_told = reader == Reader::Developer
            || match kind.as_str() {
                "transaction" => shape::is_worth_telling(&mut body),
                "log" => shape::only_what_happened(&mut body),
                _ => true,
            };
        if !is_told {
            continue;
        }
        let mut body = match reader {
            Reader::Us => match clean::item(&kind, body) {
                Some(body) => body,
                None => continue,
            },
            Reader::Developer => {
                clean::keys_out(&mut body, clean::without_known_keys);
                body
            }
        };
        if let Some(install) = receiver.install() {
            match kind.as_str() {
                "event" | "transaction" => body["user"] = json!({ "id": install }),
                "session" => body["did"] = json!(install),
                "log" => shape::whose(&mut body, install),
                _ => {}
            }
        }
        if let Some(items) = body["items"].as_array().filter(|_| kind == "log") {
            head["item_count"] = items.len().into();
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

pub(crate) async fn post(receiver: &Receiver, body: Vec<u8>) -> Result<(), String> {
    let dsn = receiver.dsn();
    let sent = receiver
        .client()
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
    use sentry::{
        ClientOptions,
        protocol::{Breadcrumb, Event},
    };

    fn receiver() -> Receiver {
        let mut receiver = Receiver::at("https://key@example.com/7").unwrap();
        receiver.is_for(Uuid::from_u128(7));
        receiver
    }

    #[test]
    fn a_receiver_that_never_answers_doesnt_keep_a_program_from_stopping() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://key@{}/7", silent.local_addr().unwrap());
        let receiver = Receiver::at(&address).unwrap();
        let transport = receiver.transport().unwrap();
        let to = To {
            receiver,
            transport,
        };
        let outbox = Outbox {
            to: RwLock::new(Some(to)),
            ..Outbox::default()
        };
        for _ in 0..100 {
            outbox.send_envelope(Event::default().into());
        }
        assert!(!outbox.flush(Duration::from_millis(100)));
    }

    #[test]
    fn a_report_is_cleaned_before_it_leaves_even_while_a_developer_sees_it_all() {
        let mut crash = Event {
            message: Some("couldn't read /home/dana/plan.md with sk-ant-REDACTED".into()),
            breadcrumbs: vec![Breadcrumb::default()].into(),
            ..Event::default()
        };
        let messages = ("gen_ai.input.messages".to_owned(), "secret-plan".into());
        crash.extra.extend([messages]);
        let crash = Envelope::from(crash);
        let sent = |reader| {
            let bytes = repacked(&crash, &receiver(), reader).unwrap();
            String::from_utf8(bytes).unwrap()
        };
        let (ours, developers) = (sent(Reader::Us), sent(Reader::Developer));
        assert!(ours.contains("couldn't read ~/… with [key]"), "{ours}");
        for private in ["dana", "secret-plan", "breadcrumbs"] {
            assert!(!ours.contains(private), "{ours}");
            assert!(developers.contains(private), "{developers}");
        }
        assert!(!developers.contains("sk-ant"), "{developers}");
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
        for reader in [Reader::Us, Reader::Developer] {
            let bytes = repacked(&event.clone().into(), &receiver(), reader);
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
        let receiver = receiver();
        let event = Event {
            message: Some("couldn't read /home/dana/plan.md".into()),
            ..Event::default()
        };
        let bytes = repacked(&event.into(), &receiver, Reader::Us).unwrap();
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
        assert_eq!(repacked(&envelope, &receiver(), Reader::Us), None);
        let sent = repacked(&envelope, &receiver(), Reader::Developer).unwrap();
        let sent = String::from_utf8(sent).unwrap();
        assert!(sent.contains("claude: [key]"), "{sent}");
    }

    #[test]
    fn what_sentry_itself_wrote_is_left_out_when_it_was_quick() {
        let is_told = |own_ms: u64, inside_ms: u64| {
            let start = SystemTime::now();
            let at = |ms| start + Duration::from_millis(ms);
            let sent = sentry::test::with_captured_envelopes_options(
                || {
                    let about = sentry::TransactionContext::new("open thread", "ui.load");
                    let whole = sentry::start_transaction_with_timestamp(about, start);
                    let inside =
                        whole.start_child_with_details("step", "draw", <_>::default(), start);
                    inside.finish_with_timestamp(at(inside_ms));
                    whole.finish_with_timestamp(at(own_ms));
                },
                ClientOptions::new().traces_sample_rate(1.0),
            );
            repacked(&sent[0], &receiver(), Reader::Us).is_some()
        };
        assert!(!is_told(100, 90));
        assert!(is_told(900, 90));
        assert!(is_told(100, 900));
    }

    #[test]
    fn what_happened_is_told_with_whose_run_and_thread_it_was_and_nothing_else() {
        let (thread, slow) = ("01MA3TW8BC297NJKRKYEXWXT25", Duration::from_millis(420));
        let told = crate::testing::happenings(|| {
            let open = || crate::happened("open thread").took(slow);
            open()
                .in_thread(thread)
                .with("meh.was_here", true)
                .with("name", "secret-plan")
                .tell();
            open()
                .in_thread("secret plan")
                .with("error.type", "cancelled")
                .tell();
            crate::happened("lose the gateway")
                .with("error.type", "timeout")
                .tell();
        });
        let [opened, left, lost] = &told[..] else {
            panic!("{told:#?}");
        };
        assert_eq!(opened["event.name"], "open thread");
        assert_eq!(opened["meh.thread"], thread);
        assert_eq!(opened["meh.took_ms"], 420.0);
        assert_eq!(opened["meh.was_here"], true);
        assert_eq!(opened["user.id"], Uuid::from_u128(7).to_string());
        assert_eq!(opened["session.id"], lost["session.id"]);
        assert_eq!(opened["session.id"].as_str().map(str::len), Some(32));
        assert_eq!(
            (&opened["level"], &left["level"]),
            (&"info".into(), &"info".into())
        );
        assert_eq!(lost["level"], "warn");
        assert!(left["meh.thread"].is_null());
        assert!(!format!("{told:?}").contains("secret"));
    }

    #[test]
    fn saying_no_stops_it_at_once_and_yes_starts_it() {
        let outbox = Outbox::default();
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let on = || outbox.to.read().unwrap().is_some();
        crate::testing::build_in("https://key@example.com/7");
        let mut setting = Setting {
            share: true,
            ..Setting::default()
        };
        assert!(!on());
        outbox.follow(&setting);
        assert!(on());
        setting.share = false;
        outbox.follow(&setting);
        assert!(!on());
    }
}
