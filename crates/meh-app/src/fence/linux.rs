use gtk::glib::object::ObjectType as _;
use std::{
    ffi::{CStr, c_char, c_int, c_void},
    mem::transmute_copy,
};
use wry::{WebView, WebViewExtUnix as _};

const WAYS_OUT: [&CStr; 2] = [c"LinkPreconnect", c"LinkDNSPrefetch"];

#[link(name = "webkit2gtk-4.1")]
unsafe extern "C" {
    fn webkit_web_view_get_settings(view: *mut c_void) -> *mut c_void;
}

struct Switches {
    all: unsafe extern "C" fn() -> *mut c_void,
    count: unsafe extern "C" fn(*mut c_void) -> usize,
    one: unsafe extern "C" fn(*mut c_void, usize) -> *mut c_void,
    drop: unsafe extern "C" fn(*mut c_void),
    name: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    set: unsafe extern "C" fn(*mut c_void, *mut c_void, c_int),
}

impl Switches {
    fn since_2_42() -> Option<Self> {
        unsafe {
            Some(Self {
                all: found(c"webkit_settings_get_all_features")?,
                count: found(c"webkit_feature_list_get_length")?,
                one: found(c"webkit_feature_list_get")?,
                drop: found(c"webkit_feature_list_unref")?,
                name: found(c"webkit_feature_get_identifier")?,
                set: found(c"webkit_settings_set_feature_enabled")?,
            })
        }
    }
}

unsafe fn found<F: Copy>(name: &CStr) -> Option<F> {
    const { assert!(size_of::<F>() == size_of::<*mut c_void>()) };
    let at = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    (!at.is_null()).then(|| unsafe { transmute_copy(&at) })
}

pub fn close_ways_out(view: &WebView) -> anyhow::Result<()> {
    let Some(switches) = Switches::since_2_42() else {
        return Ok(());
    };
    let mut closed = 0;
    unsafe {
        let settings = webkit_web_view_get_settings(view.webview().as_ptr().cast());
        let all = (switches.all)();
        for at in 0..(switches.count)(all) {
            let switch = (switches.one)(all, at);
            let name = CStr::from_ptr((switches.name)(switch));
            if WAYS_OUT.contains(&name) {
                (switches.set)(settings, switch, 0);
                closed += 1;
            }
        }
        (switches.drop)(all);
    }
    if closed != WAYS_OUT.len() {
        anyhow::bail!("WebKit's switches are gone");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn an_older_webkit_is_asked_for_nothing_it_lacks() {
        type Any = unsafe extern "C" fn();
        assert!(unsafe { found::<Any>(c"webkit_web_view_get_settings") }.is_some());
        assert!(unsafe { found::<Any>(c"webkit_from_a_later_day") }.is_none());
    }
}
