use accesskit::{
    ActionHandler, ActionRequest, ActivationHandler, Node, NodeId, Role, Tree, TreeId, TreeUpdate,
};
use accesskit_macos::SubclassingAdapter;
use meh_app_web::web::hit_test_view::Holder;
use objc2::{MainThreadMarker, MainThreadOnly, msg_send, rc::Retained};
use objc2_app_kit::{NSApplication, NSBackingStoreType, NSView, NSWindow, NSWindowStyleMask};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSDate, NSObject, NSRunLoop};
use raw_window_handle::{
    AppKitWindowHandle, HandleError, HasWindowHandle, RawWindowHandle, WindowHandle,
};
use std::{process::Command, ptr::NonNull};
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
