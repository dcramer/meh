mod artifact_menu;
mod commands;
mod credits;
mod device_model;
mod devices;
mod downloads;
mod draft_migration;
mod drafts;
mod icons;
mod keys;
mod lifecycle;
mod load;
mod lock;
mod menu;
mod models;
mod new_thread;
mod notification_reply;
mod notifications;
mod paired;
mod panel;
mod permissions;
mod phone;
mod profiles;
mod screens;
mod search_results;
mod services;
mod session_state;
mod settings;
mod sidebar;
mod sign_ins;
mod skills;
mod spaces;
mod speech;
mod sync_status;
mod temp_files;
mod thread_info;
mod thread_menu;
mod toasts;
mod todos;
mod usage;
mod view;

pub use phone::{Ear, Phone};
pub use screens::Eye;
pub use speech::Speech;

use meh_link::api::Picture;
use std::{
    ffi::{CStr, CString, c_char, c_void},
    ops::Range,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

static TELEMETRY: OnceLock<meh_telemetry::Telemetry> = OnceLock::new();

pub type Hear = extern "C" fn(*mut c_void, *const c_char);

#[derive(Clone, Copy)]
struct Caller {
    hear: Hear,
    context: usize,
}

impl Caller {
    fn tell(self, said: String) {
        let said = CString::new(said).unwrap_or_default();
        (self.hear)(self.context as *mut c_void, said.as_ptr());
    }
}

#[repr(C)]
pub struct Seen {
    watching: u64,
    bytes: *const u8,
    count: usize,
    is_video: bool,
    is_whole: bool,
    width: u32,
    height: u32,
}

pub type See = extern "C" fn(*mut c_void, *const Seen);

fn text(pointer: *const c_char) -> Option<String> {
    if pointer.is_null() {
        return None;
    }
    let text = unsafe { CStr::from_ptr(pointer) };
    Some(text.to_string_lossy().into_owned())
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
#[expect(
    clippy::missing_safety_doc,
    reason = "phone.c calls it from JNI with a valid JNIEnv and Android Context"
)]
pub unsafe extern "C" fn meh_phone_init_android(env: *mut c_void, context: *mut c_void) -> bool {
    if env.is_null() || context.is_null() {
        return false;
    }
    let mut unowned = unsafe { jni::EnvUnowned::from_raw(env.cast::<jni::sys::JNIEnv>()) };
    let outcome = unowned
        .with_env(|env| -> Result<(), jni::errors::Error> {
            let context = unsafe { jni::objects::JObject::from_raw(env, context.cast()) };
            let result = rustls_platform_verifier::android::init_with_env(env, context);
            if result.is_err() && env.exception_check() {
                env.exception_describe();
                env.exception_clear();
            }
            result
        })
        .into_outcome();
    matches!(outcome, jni::Outcome::Ok(()))
}

#[unsafe(no_mangle)]
#[expect(
    clippy::missing_safety_doc,
    reason = "the mobile apps call it, with a folder, a function and what that function gets back"
)]
pub unsafe extern "C" fn meh_phone_start(
    home: *const c_char,
    hear: Hear,
    see: See,
    context: *mut c_void,
) -> *mut Phone {
    let Some(home) = text(home) else {
        return std::ptr::null_mut();
    };
    TELEMETRY.get_or_init(|| meh_telemetry::start_without_traces("meh-phone"));
    let caller = Caller {
        hear,
        context: context as usize,
    };
    let ear: Ear = Arc::new(move |said| caller.tell(said));
    let eye: Eye = Arc::new(move |watching, frame| {
        let seen = Seen {
            watching,
            bytes: frame.bytes.0.as_ptr(),
            count: frame.bytes.0.len(),
            is_video: frame.picture == Picture::H264,
            is_whole: frame.is_whole,
            width: frame.width,
            height: frame.height,
        };
        see(caller.context as *mut c_void, &raw const seen);
    });
    match Phone::start(PathBuf::from(home), ear, eye) {
        Ok(phone) => Box::into_raw(Box::new(phone)),
        Err(error) => {
            meh_telemetry::report!(error, "couldn't start");
            std::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
#[expect(
    clippy::missing_safety_doc,
    reason = "the mobile apps call it, with what meh_phone_start gave it"
)]
pub unsafe extern "C" fn meh_phone_ask(phone: *const Phone, asked: *const c_char) {
    let (Some(phone), Some(asked)) = (unsafe { phone.as_ref() }, text(asked)) else {
        return;
    };
    phone.ask(&asked);
}

#[unsafe(no_mangle)]
#[expect(
    clippy::missing_safety_doc,
    reason = "the mobile apps call it, with what meh_phone_start gave it"
)]
pub unsafe extern "C" fn meh_phone_raise_fence(phone: *const Phone) -> u16 {
    unsafe { phone.as_ref() }.map_or(0, Phone::raise_fence)
}

#[unsafe(no_mangle)]
#[expect(
    clippy::missing_safety_doc,
    reason = "the mobile apps call it, with what meh_phone_start gave it"
)]
pub unsafe extern "C" fn meh_phone_fence(phone: *const Phone) -> u16 {
    unsafe { phone.as_ref() }.map_or(0, Phone::fence)
}

#[unsafe(no_mangle)]
#[expect(
    clippy::missing_safety_doc,
    reason = "the mobile apps call it, with what meh_phone_start gave it"
)]
pub unsafe extern "C" fn meh_phone_speech(phone: *const Phone, asked: *const c_char) {
    let (Some(phone), Some(asked)) = (unsafe { phone.as_ref() }, text(asked)) else {
        return;
    };
    phone.speech().ask(&asked);
}

#[unsafe(no_mangle)]
#[expect(
    clippy::missing_safety_doc,
    reason = "the mobile apps call it, with as many samples as it says"
)]
pub unsafe extern "C" fn meh_phone_hear(
    phone: *const Phone,
    samples: *const f32,
    count: usize,
    samples_per_second: u32,
) {
    let Some(phone) = (unsafe { phone.as_ref() }).filter(|_| !samples.is_null()) else {
        return;
    };
    let samples = unsafe { std::slice::from_raw_parts(samples, count) };
    phone.speech().pick_up(samples, samples_per_second);
}

#[unsafe(no_mangle)]
#[expect(
    clippy::missing_safety_doc,
    reason = "the mobile apps call it, with a function and what that function gets back"
)]
pub unsafe extern "C" fn meh_phone_write(
    phone: *const Phone,
    asked: *const c_char,
    hear: Hear,
    context: *mut c_void,
) {
    let Some(phone) = (unsafe { phone.as_ref() }) else {
        return;
    };
    let caller = Caller {
        hear,
        context: context as usize,
    };
    if let Some(wrote) = text(asked).and_then(|asked| phone.speech().write(&asked)) {
        caller.tell(wrote);
    }
}

#[unsafe(no_mangle)]
#[expect(
    clippy::missing_safety_doc,
    reason = "the mobile apps call it, with a function and what that function gets back"
)]
pub unsafe extern "C" fn meh_phone_glass(
    phone: *const Phone,
    asked: *const c_char,
    hear: Hear,
    context: *mut c_void,
) {
    let caller = Caller {
        hear,
        context: context as usize,
    };
    let (Some(phone), Some(asked)) = (unsafe { phone.as_ref() }, text(asked)) else {
        return;
    };
    if let Some(drawn) = phone.glass(&asked) {
        caller.tell(drawn);
    }
}

#[derive(serde::Deserialize)]
struct NewlineAsked {
    text: String,
    start: usize,
    end: usize,
}

#[derive(serde::Serialize)]
struct NewlineEdit {
    start: usize,
    end: usize,
    insert: String,
}

fn newline_edit(asked: &str) -> Option<String> {
    let asked: NewlineAsked = serde_json::from_str(asked).ok()?;
    let edit = meh_client::compose::newline(&asked.text, asked.start..asked.end)?;
    let reply = NewlineEdit {
        start: edit.replace.start,
        end: edit.replace.end,
        insert: edit.insert,
    };
    serde_json::to_string(&reply).ok()
}

#[derive(serde::Serialize)]
struct WireMarker {
    line_start: usize,
    line_end: usize,
    marker_start: usize,
    marker_end: usize,
    kind: &'static str,
    label: String,
}

fn markers_json(text: &str) -> Option<String> {
    let lists = meh_client::compose::list_markers(text);
    let mentions = meh_client::artifact_mentions::mention_tokens(text);
    if lists.is_empty() && mentions.is_empty() {
        return None;
    }
    let mut reply: Vec<_> = lists
        .into_iter()
        .map(|item| {
            let (kind, label) = match item.kind {
                meh_client::compose::MarkerKind::Bullet => ("bullet", String::new()),
                meh_client::compose::MarkerKind::Ordered { label } => ("ordered", label),
                meh_client::compose::MarkerKind::Task { checked: false } => {
                    ("task_open", String::new())
                }
                meh_client::compose::MarkerKind::Task { checked: true } => {
                    ("task_done", String::new())
                }
            };
            WireMarker {
                line_start: item.line.start,
                line_end: item.line.end,
                marker_start: item.marker.start,
                marker_end: item.marker.end,
                kind,
                label,
            }
        })
        .collect();
    reply.extend(mentions.into_iter().map(|mention| {
        let Range { start, end } = mention.range;
        WireMarker {
            line_start: text[..start].rfind('\n').map_or(0, |at| at + 1),
            line_end: text[end..].find('\n').map_or(text.len(), |at| end + at),
            marker_start: start,
            marker_end: end,
            kind: "mention",
            label: mention.label,
        }
    }));
    reply.sort_by_key(|marker| marker.marker_start);
    serde_json::to_string(&reply).ok()
}

#[unsafe(no_mangle)]
#[expect(
    clippy::missing_safety_doc,
    reason = "the mobile apps call it, with a function and what that function gets back"
)]
pub unsafe extern "C" fn meh_phone_newline(asked: *const c_char, hear: Hear, context: *mut c_void) {
    let caller = Caller {
        hear,
        context: context as usize,
    };
    if let Some(edit) = text(asked).and_then(|asked| newline_edit(&asked)) {
        caller.tell(edit);
    }
}

#[unsafe(no_mangle)]
#[expect(
    clippy::missing_safety_doc,
    reason = "the mobile apps call it, with a function and what that function gets back"
)]
pub unsafe extern "C" fn meh_phone_list_markers(
    asked: *const c_char,
    hear: Hear,
    context: *mut c_void,
) {
    let caller = Caller {
        hear,
        context: context as usize,
    };
    if let Some(markers) = text(asked).and_then(|asked| markers_json(&asked)) {
        caller.tell(markers);
    }
}

#[unsafe(no_mangle)]
#[expect(
    clippy::missing_safety_doc,
    reason = "the mobile apps call it, with a function and what that function gets back"
)]
pub unsafe extern "C" fn meh_phone_credits(asked: *const c_char, hear: Hear, context: *mut c_void) {
    let caller = Caller {
        hear,
        context: context as usize,
    };
    if let Some(said) = text(asked).and_then(|asked| credits::answer(&asked)) {
        caller.tell(said);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    pub(super) fn assert_drawing(icon: &str) {
        let engraved = format!("../../brand/icons/engraved/{icon}.svg");
        let logo = format!("../../ios/Meh/Assets.xcassets/Icons/{icon}.imageset");
        let is_ours = Path::new(&engraved).exists() || Path::new(&logo).exists();
        assert!(is_ours, "{icon} isn't one of meh's icons");
    }

    #[test]
    fn newline_ffi_continues_and_exits_bullets() {
        let cont = newline_edit(r#"{"text":"- first","start":7,"end":7}"#).unwrap();
        let cont: serde_json::Value = serde_json::from_str(&cont).unwrap();
        assert_eq!(
            cont,
            serde_json::json!({"start": 7, "end": 7, "insert": "\n- "})
        );

        let exit = newline_edit(r#"{"text":"- ","start":2,"end":2}"#).unwrap();
        let exit: serde_json::Value = serde_json::from_str(&exit).unwrap();
        assert_eq!(
            exit,
            serde_json::json!({"start": 0, "end": 2, "insert": ""})
        );

        assert_eq!(newline_edit(r#"{"text":"plain","start":5,"end":5}"#), None);
    }

    #[test]
    fn list_markers_ffi_returns_bullets_ordered_and_tasks() {
        assert_eq!(markers_json("plain text"), None);
        let raw = markers_json("* one\n1. two\n- [x] done").unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            parsed,
            serde_json::json!([
                {"line_start": 0, "line_end": 5, "marker_start": 0, "marker_end": 2, "kind": "bullet", "label": ""},
                {"line_start": 6, "line_end": 12, "marker_start": 6, "marker_end": 9, "kind": "ordered", "label": "1."},
                {"line_start": 13, "line_end": 23, "marker_start": 13, "marker_end": 19, "kind": "task_done", "label": ""}
            ])
        );
    }

    #[test]
    fn markers_ffi_returns_mentions_between_lists_in_order() {
        let id = meh_proto::id::ArtifactId::made_at(5);
        let (short, long) = (
            format!("@UI [artifact:{id}]"),
            format!("@Übersicht 🙂 [artifact:{id}]"),
        );
        let text = format!("é\n- {short} and {long} now\n- two\n{short}");
        let raw = markers_json(&text).unwrap();
        let parsed: Vec<serde_json::Value> = serde_json::from_str(&raw).unwrap();
        let place = |marker: &serde_json::Value, from: &str, to: &str| {
            let at = |key: &str| marker[key].as_u64().unwrap() as usize;
            text[at(from)..at(to)].to_owned()
        };
        let found: Vec<_> = parsed
            .iter()
            .map(|marker| {
                (
                    marker["kind"].as_str().unwrap(),
                    marker["label"].as_str().unwrap(),
                    place(marker, "marker_start", "marker_end"),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                ("bullet", "", "- ".to_owned()),
                ("mention", "@UI", short.clone()),
                ("mention", "@Übersicht 🙂", long.clone()),
                ("bullet", "", "- ".to_owned()),
                ("mention", "@UI", short.clone()),
            ]
        );
        let line = |at: usize| place(&parsed[at], "line_start", "line_end");
        assert_eq!(line(2), format!("- {short} and {long} now"));
        assert_eq!(line(4), short);
        assert_eq!(markers_json("@UI [artifact:nope] me@example.com"), None);
    }
}
