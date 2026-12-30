use anyhow::Context as _;
use futures_channel::oneshot;
use gtk::{
    gio::ffi::GAsyncResult,
    glib::{
        self,
        ffi::{g_dir_make_tmp, gpointer},
        gobject_ffi::{GObject, g_object_unref},
        object::ObjectType as _,
        translate::{ToGlibPtr as _, from_glib_full},
    },
};
use meh_client::domain_proxy::ONLY_NAMES;
use std::{
    ffi::{CStr, c_char, c_int, c_void},
    mem::transmute_copy,
    path::PathBuf,
    ptr::null_mut,
};
use webkit2gtk_sys::{
    WebKitUserContentFilter, webkit_user_content_filter_store_new,
    webkit_user_content_filter_store_save, webkit_user_content_filter_store_save_finish,
    webkit_user_content_filter_unref, webkit_user_content_manager_add_filter,
    webkit_web_view_get_settings, webkit_web_view_get_user_content_manager,
};
use wry::{WebView, WebViewExtUnix as _};

const PRECONNECT: &CStr = c"LinkPreconnect";
const DNS_PREFETCH: [&CStr; 2] = [c"DNSPrefetching", c"LinkDNSPrefetch"];

pub struct Rules(*mut WebKitUserContentFilter);

impl Drop for Rules {
    fn drop(&mut self) {
        unsafe { webkit_user_content_filter_unref(self.0) };
    }
}

struct Compiling {
    folder: PathBuf,
    tell: oneshot::Sender<Result<Rules, glib::Error>>,
}

pub async fn compile_rules() -> anyhow::Result<Rules> {
    let folder = own_folder().context("a page's rules have no folder")?;
    let (tell, told) = oneshot::channel();
    unsafe {
        let store = webkit_user_content_filter_store_new(folder.to_glib_none().0);
        webkit_user_content_filter_store_save(
            store,
            c"meh-only-names".as_ptr(),
            glib::Bytes::from_static(ONLY_NAMES.as_bytes())
                .to_glib_none()
                .0,
            null_mut(),
            Some(compiled),
            Box::into_raw(Box::new(Compiling { folder, tell })).cast(),
        );
        g_object_unref(store.cast());
    }
    let made = told.await.context("a page's rules never came")?;
    made.context("a page's rules")
}

fn own_folder() -> Result<PathBuf, glib::Error> {
    let mut error = null_mut();
    let made = unsafe { g_dir_make_tmp(c"meh-page-rules-XXXXXX".as_ptr(), &mut error) };
    match made.is_null() {
        true => Err(unsafe { from_glib_full(error) }),
        false => Ok(unsafe { from_glib_full(made) }),
    }
}

unsafe extern "C" fn compiled(store: *mut GObject, result: *mut GAsyncResult, its: gpointer) {
    let Compiling { folder, tell } = *unsafe { Box::from_raw(its.cast::<Compiling>()) };
    let mut error = null_mut();
    let made =
        unsafe { webkit_user_content_filter_store_save_finish(store.cast(), result, &mut error) };
    let _ = std::fs::remove_dir_all(folder);
    let _ = tell.send(match made.is_null() {
        true => Err(unsafe { from_glib_full(error) }),
        false => Ok(Rules(made)),
    });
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

pub fn close_ways_out(view: &WebView, rules: &Rules) -> anyhow::Result<()> {
    let view = view.webview().as_ptr().cast();
    unsafe {
        webkit_user_content_manager_add_filter(
            webkit_web_view_get_user_content_manager(view),
            rules.0,
        );
        if let (Some(get_context), Some(get_security), Some(register_cors)) = (
            found::<unsafe extern "C" fn(*mut c_void) -> *mut c_void>(
                c"webkit_web_view_get_context",
            ),
            found::<unsafe extern "C" fn(*mut c_void) -> *mut c_void>(
                c"webkit_web_context_get_security_manager",
            ),
            found::<unsafe extern "C" fn(*mut c_void, *const c_char)>(
                c"webkit_security_manager_register_uri_scheme_as_cors_enabled",
            ),
        ) {
            let ctx = get_context(view.cast());
            if !ctx.is_null() {
                let sec = get_security(ctx);
                if !sec.is_null() {
                    register_cors(sec, c"meh-app".as_ptr());
                }
            }
        }
    }
    let Some(switches) = Switches::since_2_42() else {
        return Ok(());
    };
    let mut is_preconnect_off = false;
    unsafe {
        let settings = webkit_web_view_get_settings(view);
        let all = (switches.all)();
        for at in 0..(switches.count)(all) {
            let switch = (switches.one)(all, at);
            let name = CStr::from_ptr((switches.name)(switch));
            if name == PRECONNECT || DNS_PREFETCH.contains(&name) {
                (switches.set)(settings.cast(), switch, 0);
                is_preconnect_off |= name == PRECONNECT;
            }
        }
        (switches.drop)(all);
    }
    if !is_preconnect_off {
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
        std::hint::black_box(webkit_web_view_get_settings as *const ());
        assert!(unsafe { found::<Any>(c"webkit_web_view_get_settings") }.is_some());
        assert!(unsafe { found::<Any>(c"webkit_from_a_later_day") }.is_none());
    }
}
