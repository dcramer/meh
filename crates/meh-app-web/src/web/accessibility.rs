use super::hit_test_view::Holder;
use objc2::{
    msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Imp, Sel},
    sel,
};
use objc2_app_kit::{NSAccessibilityUnignoredChildren, NSView};
use objc2_core_foundation::CGPoint;
use objc2_foundation::NSArray;
use std::{mem::transmute, sync::OnceLock};

type Children = unsafe extern "C-unwind" fn(&NSView, Sel) -> *mut NSArray;
type Focused = unsafe extern "C-unwind" fn(&NSView, Sel) -> *mut AnyObject;
type HitTest = unsafe extern "C-unwind" fn(&NSView, Sel, CGPoint) -> *mut AnyObject;

struct AccessKit {
    children: Children,
    focused: Focused,
    hit_test: HitTest,
}

static ACCESS_KIT: OnceLock<AccessKit> = OnceLock::new();

pub fn include_pages(content: &NSView) {
    let object: &AnyObject = content;
    let classes = std::iter::successors(Some(object.class()), |class| class.superclass());
    let is_access_kit =
        |class: &&AnyClass| class.name().to_bytes().starts_with(b"AccessKitSubclassOf");
    let Some(class) = { classes }.find(is_access_kit) else {
        return;
    };
    ACCESS_KIT.get_or_init(|| unsafe {
        let original = |method: Sel| {
            let method = class.instance_method(method);
            method.expect("every view has it").implementation()
        };
        let access_kit = AccessKit {
            children: transmute::<Imp, Children>(original(sel!(accessibilityChildren))),
            focused: transmute::<Imp, Focused>(original(sel!(accessibilityFocusedUIElement))),
            hit_test: transmute::<Imp, HitTest>(original(sel!(accessibilityHitTest:))),
        };
        let replace = |method: Sel, with: Imp| {
            let method = class.instance_method(method);
            method.expect("every view has it").set_implementation(with);
        };
        replace(
            sel!(accessibilityChildren),
            transmute::<Children, Imp>(children),
        );
        replace(
            sel!(accessibilityFocusedUIElement),
            transmute::<Focused, Imp>(focused),
        );
        replace(
            sel!(accessibilityHitTest:),
            transmute::<HitTest, Imp>(hit_test),
        );
        access_kit
    });
}

fn access_kit() -> &'static AccessKit {
    ACCESS_KIT
        .get()
        .expect("it's kept before a method is replaced")
}

fn holders(view: &NSView) -> Vec<Retained<Holder>> {
    let inside = view.subviews().to_vec().into_iter();
    inside
        .flat_map(|view| match view.downcast::<Holder>() {
            Ok(holder) => vec![holder],
            Err(view) => holders(&view),
        })
        .collect()
}

unsafe extern "C-unwind" fn children(content: &NSView, method: Sel) -> *mut NSArray {
    let own = unsafe { (access_kit().children)(content, method) };
    let pages: Vec<Retained<AnyObject>> = holders(content)
        .iter()
        .filter_map(|holder| holder.visible_page())
        .map(Into::into)
        .collect();
    if pages.is_empty() {
        return own;
    }
    let mut all = unsafe { Retained::retain(own) }.map_or_else(Vec::new, |own| own.to_vec());
    let pages = NSArray::from_retained_slice(&pages);
    all.extend(unsafe { NSAccessibilityUnignoredChildren(&pages) }.to_vec());
    Retained::autorelease_return(NSArray::from_retained_slice(&all))
}

unsafe extern "C-unwind" fn focused(content: &NSView, method: Sel) -> *mut AnyObject {
    let responder = content.window().and_then(|window| window.firstResponder());
    let page = responder
        .and_then(|responder| responder.downcast::<NSView>().ok())
        .and_then(|view| {
            let pages = holders(content);
            let mut pages = pages.iter().filter_map(|holder| holder.visible_page());
            pages.find(|page| view.isDescendantOf(page))
        });
    match page {
        Some(page) => unsafe { msg_send![&page, accessibilityFocusedUIElement] },
        None => unsafe { (access_kit().focused)(content, method) },
    }
}

unsafe extern "C-unwind" fn hit_test(
    content: &NSView,
    method: Sel,
    point: CGPoint,
) -> *mut AnyObject {
    let page = content.window().and_then(|window| {
        let in_window = window.convertPointFromScreen(point);
        let holders = holders(content);
        let mut above_first = holders.iter().rev();
        above_first.find_map(|holder| holder.visible_page_at(in_window))
    });
    match page {
        Some(page) => unsafe { msg_send![&page, accessibilityHitTest: point] },
        None => unsafe { (access_kit().hit_test)(content, method, point) },
    }
}
