mod drafts;
mod models;
mod naming;
mod panel;
mod phone;
mod profiles;
mod skills;
mod speech;
mod starting;
mod usage;
mod view;

pub use phone::{Ear, Phone};
pub use speech::Speech;

use std::{
    ffi::{CStr, CString, c_char, c_void},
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

fn text(pointer: *const c_char) -> Option<String> {
    if pointer.is_null() {
        return None;
    }
    let text = unsafe { CStr::from_ptr(pointer) };
    Some(text.to_string_lossy().into_owned())
}

#[unsafe(no_mangle)]
#[expect(
    clippy::missing_safety_doc,
    reason = "only the iPhone app calls it, with a folder, a function and what that function gets back"
)]
pub unsafe extern "C" fn meh_phone_start(
    home: *const c_char,
    hear: Hear,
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
    match Phone::start(PathBuf::from(home), ear) {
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
    reason = "only the iPhone app calls it, with what meh_phone_start gave it"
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
    reason = "only the iPhone app calls it, with what meh_phone_start gave it"
)]
pub unsafe extern "C" fn meh_phone_raise_fence(phone: *const Phone) -> u16 {
    unsafe { phone.as_ref() }.map_or(0, Phone::raise_fence)
}

#[unsafe(no_mangle)]
#[expect(
    clippy::missing_safety_doc,
    reason = "only the iPhone app calls it, with what meh_phone_start gave it"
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
    reason = "only the iPhone app calls it, with as many samples as it says"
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
    reason = "only the iPhone app calls it, with a function and what that function gets back"
)]
pub unsafe extern "C" fn meh_phone_write(asked: *const c_char, hear: Hear, context: *mut c_void) {
    let caller = Caller {
        hear,
        context: context as usize,
    };
    if let Some(wrote) = text(asked).and_then(|asked| speech::write(&asked)) {
        caller.tell(wrote);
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

#[unsafe(no_mangle)]
#[expect(
    clippy::missing_safety_doc,
    reason = "only the iPhone app calls it, with a function and what that function gets back"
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newline_ffi_continues_and_exits_bullets() {
        let cont = newline_edit(r#"{"text":"- first","start":7,"end":7}"#).unwrap();
        let cont: serde_json::Value = serde_json::from_str(&cont).unwrap();
        assert_eq!(
            cont,
            serde_json::json!({"start": 7, "end": 7, "insert": "\n- "})
        );

        let star = newline_edit(r#"{"text":"  * first","start":9,"end":9}"#).unwrap();
        let star: serde_json::Value = serde_json::from_str(&star).unwrap();
        assert_eq!(
            star,
            serde_json::json!({"start": 9, "end": 9, "insert": "\n  * "})
        );

        let exit = newline_edit(r#"{"text":"- ","start":2,"end":2}"#).unwrap();
        let exit: serde_json::Value = serde_json::from_str(&exit).unwrap();
        assert_eq!(
            exit,
            serde_json::json!({"start": 0, "end": 2, "insert": ""})
        );

        assert_eq!(newline_edit(r#"{"text":"plain","start":5,"end":5}"#), None);
    }
}
