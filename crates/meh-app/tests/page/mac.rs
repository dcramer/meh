use objc2::{MainThreadMarker, MainThreadOnly, msg_send, rc::Retained};
use objc2_app_kit::{NSApplication, NSBackingStoreType, NSView, NSWindow, NSWindowStyleMask};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSDate, NSRunLoop};
use raw_window_handle::{
    AppKitWindowHandle, HandleError, HasWindowHandle, RawWindowHandle, WindowHandle,
};
use std::{process::Command, ptr::NonNull};
use wry::{WebView, WebViewExtMacOS as _};

pub struct NeverShown {
    _window: Retained<NSWindow>,
    view: Retained<NSView>,
}

impl HasWindowHandle for NeverShown {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let view = NonNull::from(&*self.view).cast();
        let handle = RawWindowHandle::AppKit(AppKitWindowHandle::new(view));
        Ok(unsafe { WindowHandle::borrow_raw(handle) })
    }
}

pub fn never_shown() -> NeverShown {
    let main = MainThreadMarker::new().unwrap();
    NSApplication::sharedApplication(main);
    let size = CGRect::new(CGPoint::new(0., 0.), CGSize::new(400., 300.));
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(main),
            size,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            true,
        )
    };
    let view = window.contentView().unwrap();
    NeverShown {
        _window: window,
        view,
    }
}

pub fn turns() {
    NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.02));
}

pub fn is_made(_: &WebView) {}

pub fn crashes_now(view: &WebView) {
    let page: i32 = unsafe { msg_send![&view.webview(), _webProcessIdentifier] };
    let killed = Command::new("kill")
        .args(["-9", &page.to_string()])
        .status();
    assert!(killed.unwrap().success());
}
