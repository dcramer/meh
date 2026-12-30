use crate::{error_kind::KIND, scrub};
use sentry::protocol::{Context, Event, Exception, Frame, Mechanism, Stacktrace, Value};

pub(crate) const FIELDS: &str = "Rust Tracing Fields";

pub fn found(mut event: Event<'static>) -> Event<'static> {
    let known = event.extra.remove(KIND);
    let Some(Context::Other(fields)) = event.contexts.get_mut(FIELDS) else {
        return event;
    };
    let mut take = |name: &str| match fields.remove(name) {
        Some(Value::String(text)) if !text.is_empty() => Some(text),
        _ => None,
    };
    let kind = take("exception.type");
    let stack = take("exception.stacktrace");
    let Some(why) = take("exception.message") else {
        return event;
    };
    let known = if stack.is_some() {
        Some(scrub::own_words(&why).into())
    } else {
        known
    };
    let ty = kind.or(event.message.clone());
    let stacktrace = if let Some(stack) = stack {
        let frames = frames(&stack);
        (!frames.is_empty()).then(|| Stacktrace {
            frames,
            ..Stacktrace::default()
        })
    } else {
        let thread = event.threads.values.iter_mut().find(|t| t.current);
        let mut stack = thread.and_then(|thread| thread.stacktrace.take());
        if let Some(stack) = &mut stack {
            up_to_meh(&mut stack.frames);
        }
        stack
    };
    event.exception.values.push(Exception {
        ty: ty.unwrap_or_else(|| "Error".to_owned()),
        value: Some(why),
        mechanism: known.map(|known| Mechanism {
            ty: "generic".to_owned(),
            data: [(KIND.to_owned(), known)].into(),
            ..Mechanism::default()
        }),
        stacktrace,
        ..Exception::default()
    });
    event.threads.values.retain(|t| t.stacktrace.is_some());
    event
}

fn is_own(frame: &Frame) -> bool {
    let name = frame.function.as_deref().unwrap_or_default();
    let name = name.trim_start_matches(['<', '&']);
    let file = frame.abs_path.as_deref().unwrap_or_default();
    super::OWN.iter().any(|own| name.starts_with(own))
        || file.replace('\\', "/").contains("crates/meh")
}

fn up_to_meh(frames: &mut Vec<Frame>) {
    if let Some(last) = frames.iter().rposition(is_own) {
        frames.truncate(last + 1);
    }
}

fn frames(stack: &str) -> Vec<Frame> {
    let mut frames: Vec<_> = stack
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let (name, place) = if let Some(rest) = line.strip_prefix("at ") {
                match rest
                    .strip_suffix(')')
                    .and_then(|rest| rest.split_once(" ("))
                {
                    Some(parts) => parts,
                    None => ("", rest),
                }
            } else {
                line.split_once('@')?
            };
            let mut parts = place.rsplitn(3, ':');
            let column = parts.next()?.parse().ok()?;
            let row = parts.next()?.parse().ok()?;
            Some(Frame {
                function: (!name.is_empty()).then(|| name.to_owned()),
                filename: parts.next().map(str::to_owned),
                lineno: Some(row),
                colno: Some(column),
                in_app: Some(true),
                ..Frame::default()
            })
        })
        .collect();
    frames.reverse();
    frames
}

#[cfg(test)]
mod tests {
    use super::*;
    use sentry::{ClientOptions, integrations::tracing::ErrorLayer};
    use tracing_subscriber::prelude::*;

    fn logged(run: impl FnOnce()) -> Exception {
        let options = ClientOptions::new()
            .attach_stacktrace(true)
            .before_send(|event| Some(found(event)));
        let mut events = sentry::test::with_captured_events_options(
            || {
                let layers = tracing_subscriber::registry().with(ErrorLayer::new());
                tracing::subscriber::with_default(layers, run);
            },
            sentry::apply_defaults(options),
        );
        assert_eq!(events.len(), 1);
        let mut event = events.remove(0);
        assert_eq!(event.exception.len(), 1);
        event.exception.values.remove(0)
    }

    #[test]
    fn what_was_logged_is_an_exception_with_a_stack() {
        let why = "the disk is full";
        let logged = logged(|| tracing::error!("exception.message" = why, "couldn't save"));
        assert_eq!(logged.ty, "couldn't save");
        assert_eq!(logged.value.unwrap(), why);
        let frames = logged.stacktrace.unwrap().frames;
        let last = frames.last().unwrap();
        assert!(is_own(last), "{last:?}");
    }

    #[test]
    fn a_stack_ends_in_our_own_code_when_its_name_doesnt_say_so() {
        let frame = |function: &str, file: &str| Frame {
            function: Some(function.to_owned()),
            abs_path: Some(file.to_owned()),
            ..Frame::default()
        };
        for ours in [
            "/home/dana/meh/crates/mehd/src/worker/actor.rs",
            r"C:\meh\crates\meh-app\src\shell.rs",
            "crates/meh-link/src/listen.rs",
        ] {
            let mut frames = vec![
                frame("poll<tokio>", "/cargo/tokio/src/core.rs"),
                frame("{async_fn#0}", ours),
                frame("capture_event", "/cargo/sentry-core/src/api.rs"),
            ];
            up_to_meh(&mut frames);
            assert_eq!(frames.len(), 2, "{ours}");
        }
    }

    #[test]
    fn a_pages_error_has_its_own_stack() {
        let names = |stack: &str| {
            let logged = logged(|| {
                tracing::error!(
                    "exception.type" = "TypeError",
                    "exception.message" = "null is not an object",
                    "exception.stacktrace" = stack,
                    "the conversation page broke"
                );
            });
            assert_eq!(logged.ty, "TypeError");
            let frames = logged.stacktrace.unwrap().frames;
            frames
                .into_iter()
                .map(|f| {
                    (
                        f.function.unwrap_or_default(),
                        f.lineno.unwrap(),
                        f.colno.unwrap(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let expected = [(String::new(), 31, 9), ("render".to_owned(), 31, 9587)];
        assert_eq!(
            names("render@meh://page/:31:9587\n@meh://page/:31:9"),
            expected
        );
        let chromium =
            "TypeError: no\n    at render (http://meh.page/:31:9587)\n    at http://meh.page/:31:9";
        assert_eq!(names(chromium), expected);
    }

    #[test]
    fn own_frames_include_native_extension_crates() {
        let frame = |function: &str| Frame {
            function: Some(function.to_owned()),
            ..Frame::default()
        };
        assert!(is_own(&frame("mehd::worker::run")));
        assert!(is_own(&frame("meh_codex::session::run")));
        assert!(is_own(&frame("meh_antigravity::start")));
        assert!(!is_own(&frame("tokio::runtime::park")));
    }
}
