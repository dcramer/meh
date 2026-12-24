use anyhow::Context as _;
use block2::RcBlock;
use futures_channel::oneshot;
use meh_client::fence::ONLY_NAMES;
use objc2::{ClassType as _, MainThreadMarker, msg_send, rc::Retained, sel};
use objc2_foundation::{NSArray, NSError, NSObject, NSObjectProtocol as _, NSString, ns_string};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKPreferences, WKWebViewConfiguration,
    WKWebsiteDataStore,
};
use std::{
    cell::Cell,
    ffi::{CStr, CString, c_char, c_void},
    ptr::null_mut,
};

const WAYS_OUT: [&str; 5] = [
    "LinkPreconnect",
    "DNSPrefetchingEnabled",
    "LinkDNSPrefetchEnabled",
    "PeerConnectionEnabled",
    "WebTransportEnabled",
];

const ANY_LIBRARY: *mut c_void = -2_isize as *mut c_void;

type Connects = unsafe extern "C" fn(*mut NSObject, *mut NSObject) -> *mut NSObject;
type FailsOver = unsafe extern "C" fn(*mut NSObject, bool);

#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_endpoint_create_host(host: *const c_char, port: *const c_char) -> *mut NSObject;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

pub async fn closed(port: u16) -> anyhow::Result<Retained<WKWebViewConfiguration>> {
    let rules = rules().await?;
    let main = main_thread()?;
    let store = unsafe { WKWebsiteDataStore::nonPersistentDataStore(main) };
    if store.respondsToSelector(sel!(setProxyConfigurations:)) {
        let proxy = proxy(port).context("a page's proxy can't be made")?;
        let proxies = NSArray::from_retained_slice(&[proxy]);
        let _: () = unsafe { msg_send![&store, setProxyConfigurations: &*proxies] };
    }
    let made = unsafe { WKWebViewConfiguration::new(main) };
    unsafe {
        made.setWebsiteDataStore(&store);
        made.userContentController().addContentRuleList(&rules);
        close_ways_out(&made.preferences());
    }
    Ok(made)
}

fn close_ways_out(preferences: &WKPreferences) {
    let its = WKPreferences::class();
    let takes_them = preferences.respondsToSelector(sel!(_setEnabled:forFeature:));
    if !takes_them || !its.metaclass().responds_to(sel!(_features)) {
        return;
    }
    let features: Retained<NSArray<NSObject>> = unsafe { msg_send![its, _features] };
    for feature in features {
        let key: Retained<NSString> = unsafe { msg_send![&feature, key] };
        if WAYS_OUT.contains(&&*key.to_string()) {
            let _: () =
                unsafe { msg_send![preferences, _setEnabled: false, forFeature: &*feature] };
        }
    }
}

fn main_thread() -> anyhow::Result<MainThreadMarker> {
    MainThreadMarker::new().context("a page needs the main thread")
}

async fn rules() -> anyhow::Result<Retained<WKContentRuleList>> {
    let (tell, told) = oneshot::channel();
    let tell = Cell::new(Some(tell));
    let done = RcBlock::new(move |made: *mut WKContentRuleList, error: *mut NSError| {
        let made = unsafe { Retained::retain(made) };
        let error = unsafe { error.as_ref() }.map(|error| error.localizedDescription().to_string());
        if let Some(tell) = tell.take() {
            let _ = tell.send(made.ok_or(error));
        }
    });
    let store = unsafe { WKContentRuleListStore::defaultStore(main_thread()?) };
    unsafe {
        store
            .context("there's nowhere to keep a page's rules")?
            .compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
                Some(ns_string!("meh-only-names")),
                Some(&NSString::from_str(ONLY_NAMES)),
                Some(&done),
            );
    }
    drop(done);
    let made = told.await.context("a page's rules never came")?;
    made.map_err(|error| anyhow::anyhow!("a page's rules: {}", error.unwrap_or_default()))
}

fn proxy(port: u16) -> Option<Retained<NSObject>> {
    let connects = named(c"nw_proxy_config_create_http_connect")?;
    let fails_over = named(c"nw_proxy_config_set_failover_allowed")?;
    let port = CString::new(port.to_string()).ok()?;
    unsafe {
        let connects = std::mem::transmute::<*mut c_void, Connects>(connects);
        let fails_over = std::mem::transmute::<*mut c_void, FailsOver>(fails_over);
        let at = nw_endpoint_create_host(c"127.0.0.1".as_ptr(), port.as_ptr());
        let at = Retained::from_raw(at)?;
        let proxy = connects(Retained::as_ptr(&at).cast_mut(), null_mut());
        let proxy = Retained::from_raw(proxy)?;
        fails_over(Retained::as_ptr(&proxy).cast_mut(), false);
        Some(proxy)
    }
}

fn named(name: &CStr) -> Option<*mut c_void> {
    let found = unsafe { dlsym(ANY_LIBRARY, name.as_ptr()) };
    (!found.is_null()).then_some(found)
}
