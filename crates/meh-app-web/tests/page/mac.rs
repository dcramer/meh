use accesskit::{
    ActionHandler, ActionRequest, ActivationHandler, Node, NodeId, Role, Tree, TreeId, TreeUpdate,
};
use accesskit_macos::SubclassingAdapter;
use meh_app_web::web::hit_test_view::Holder;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool},
    sel,
};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSEvent, NSEventModifierFlags, NSEventType, NSResponder,
    NSView, NSWindow, NSWindowStyleMask,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSDate, NSObject, NSRunLoop, NSString};
use raw_window_handle::{
    AppKitWindowHandle, HandleError, HasWindowHandle, RawWindowHandle, WindowHandle,
};
use std::{cell::Cell, process::Command, ptr::NonNull};
use wry::{WebView, WebViewExtMacOS as _};

pub struct NeverShown {
    pub window: Retained<NSWindow>,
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
    NeverShown { window, view }
}

pub fn turns() {
    NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.02));
}

pub fn crashes_now(view: &WebView) {
    let page: i32 = unsafe { msg_send![&view.webview(), _webProcessIdentifier] };
    let killed = Command::new("kill")
        .args(["-9", &page.to_string()])
        .status();
    assert!(killed.unwrap().success());
}

pub fn close(view: WebView) {
    drop(view);
}

pub const BUTTON: NodeId = NodeId(1);

struct OneButton;

impl ActivationHandler for OneButton {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        let mut root = Node::new(Role::GenericContainer);
        root.set_children([BUTTON]);
        let mut button = Node::new(Role::Button);
        button.set_label("Own");
        button.set_bounds(accesskit::Rect::new(0., 0., 800., 600.));
        Some(TreeUpdate {
            nodes: vec![(NodeId(0), root), (BUTTON, button)],
            tree: Some(Tree::new(NodeId(0))),
            tree_id: TreeId::ROOT,
            focus: BUTTON,
        })
    }
}

impl ActionHandler for OneButton {
    fn do_action(&mut self, _: ActionRequest) {}
}

pub struct ScreenReader {
    pub content: Retained<NSView>,
    _adapter: SubclassingAdapter,
}

impl ScreenReader {
    pub fn on(shown: &NeverShown) -> Self {
        let window = Retained::as_ptr(&shown.window).cast_mut().cast();
        let mut adapter = unsafe { SubclassingAdapter::for_window(window, OneButton, OneButton) };
        adapter.update_view_focus_state(true);
        Self {
            content: shown.window.contentView().unwrap(),
            _adapter: adapter,
        }
    }

    pub fn children(&self) -> Vec<Retained<NSObject>> {
        let children: Retained<NSArray<NSObject>> =
            unsafe { msg_send![&self.content, accessibilityChildren] };
        children.to_vec()
    }

    pub fn at(&self, x: f64, y: f64) -> Option<Retained<NSObject>> {
        let window = self.content.window().unwrap();
        let point = window.convertPointToScreen(CGPoint::new(x, y));
        unsafe { msg_send![&self.content, accessibilityHitTest: point] }
    }

    pub fn focused(&self) -> Option<Retained<NSObject>> {
        unsafe { msg_send![&self.content, accessibilityFocusedUIElement] }
    }
}

pub fn accessible_content(view: &WebView) -> Option<Retained<NSArray<NSObject>>> {
    unsafe { msg_send![&view.webview(), accessibilityChildren] }
}

pub fn a_screen_reader_finds_the_page(view: &WebView, shown: &NeverShown, reader: &ScreenReader) {
    let own = reader.children();
    assert_eq!(own.len(), 1);
    let is_own = |found: Option<Retained<NSObject>>| found.as_ref() == Some(&own[0]);
    assert!(is_own(reader.at(50., 50.)));

    let page = view.webview();
    let holder = Holder::around(&page).unwrap();
    page.setFrame(CGRect::new(CGPoint::new(0., 0.), CGSize::new(200., 300.)));
    let with_page = reader.children();
    assert_eq!(with_page[0], own[0]);
    assert!(with_page.len() > 1, "the page isn't among {with_page:?}");
    assert!(reader.at(50., 50.).is_some_and(|found| found != own[0]));
    assert!(is_own(reader.at(300., 50.)), "beside the page");

    let hole = CGRect::new(CGPoint::new(0., 0.), CGSize::new(100., 100.));
    holder.set_holes_in_page(vec![page.convertRect_fromView(hole, Some(&holder))]);
    let clicks = |x, y| {
        let clicked = holder.hitTest(CGPoint::new(x, y));
        clicked.is_some_and(|view| view.isDescendantOf(&page))
    };
    assert!(is_own(reader.at(50., 50.)), "over the page");
    assert!(!is_own(reader.at(50., 200.)));
    assert!(!clicks(50., 50.) && clicks(50., 200.));

    page.setFrameOrigin(CGPoint::new(100., 0.));
    assert!(is_own(reader.at(150., 50.)), "moved with the page");
    assert!(!is_own(reader.at(250., 50.)));
    assert!(!clicks(150., 50.) && clicks(250., 50.));
    page.setFrameOrigin(CGPoint::new(0., 0.));

    assert!(is_own(reader.focused()));
    assert!(shown.window.makeFirstResponder(Some(&page)));
    assert!(reader.focused().is_some_and(|found| found != own[0]));

    page.setHidden(true);
    assert_eq!(reader.children(), own);
    assert!(is_own(reader.at(50., 200.)));
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MehTestKeyEquivalentHost"]
    #[ivars = Cell<usize>]
    pub struct KeyEquivalentHost;

    impl KeyEquivalentHost {
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, _event: *mut AnyObject) -> Bool {
            self.ivars().set(self.ivars().get() + 1);
            Bool::YES
        }
    }
);

impl KeyEquivalentHost {
    pub fn in_window(shown: &NeverShown) -> Retained<Self> {
        let main = MainThreadMarker::new().unwrap();
        let host = Self::alloc(main).set_ivars(Cell::new(0));
        let host: Retained<Self> =
            unsafe { msg_send![super(host), initWithFrame: shown.view.bounds()] };
        shown.view.addSubview(&host);
        host
    }

    pub fn taken(&self) -> usize {
        self.ivars().get()
    }
}

pub struct HostedIn<'a>(pub &'a NSView);

impl HasWindowHandle for HostedIn<'_> {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let view = NonNull::from(self.0).cast();
        let handle = RawWindowHandle::AppKit(AppKitWindowHandle::new(view));
        Ok(unsafe { WindowHandle::borrow_raw(handle) })
    }
}

pub fn cmd_key(shown: &NeverShown, key: &str, key_code: u16) -> Retained<NSEvent> {
    key_with_flags(shown, key, key_code, NSEventModifierFlags::Command)
}

pub fn key_with_flags(
    shown: &NeverShown,
    key: &str,
    key_code: u16,
    flags: NSEventModifierFlags,
) -> Retained<NSEvent> {
    let chars = NSString::from_str(key);
    NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        CGPoint::new(0., 0.),
        flags,
        0.,
        shown.window.windowNumber(),
        None,
        &chars,
        &chars,
        false,
        key_code,
    )
    .unwrap()
}

pub fn send_select_all_to_first_responder(window: &NSWindow) {
    let responder = window
        .firstResponder()
        .expect("window has a first responder");
    let responds: bool = unsafe { msg_send![&responder, respondsToSelector: sel!(selectAll:)] };
    assert!(responds, "first responder handles selectAll:");
    let _: () = unsafe { msg_send![&responder, selectAll: std::ptr::null::<AnyObject>()] };
}

pub fn first_responder_handles_paste(window: &NSWindow) -> bool {
    window
        .firstResponder()
        .is_some_and(|responder| unsafe { msg_send![&responder, respondsToSelector: sel!(paste:)] })
}
