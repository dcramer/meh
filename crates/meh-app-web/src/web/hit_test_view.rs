use super::{accessibility, clip_rects::Area};
use anyhow::Context as _;
use objc2::{
    ClassType as _, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, Imp, Sel},
    sel,
};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSEventModifierFlags, NSEventType, NSResponder, NSView,
};
use objc2_core_foundation::{CGPoint, CGRect};
use objc2_foundation::{NSObject, NSString};
use std::{
    cell::RefCell,
    collections::HashMap,
    mem::transmute,
    sync::{Mutex, OnceLock},
};

type PerformKeyEquivalent = unsafe extern "C-unwind" fn(&NSView, Sel, *mut AnyObject) -> Bool;

static HOST_KEY_EQUIVALENTS: OnceLock<Mutex<HashMap<usize, PerformKeyEquivalent>>> =
    OnceLock::new();

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MehPageHolder"]
    #[ivars = RefCell<Vec<CGRect>>]
    pub struct Holder;

    impl Holder {
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: CGPoint) -> Option<Retained<NSView>> {
            let hit: Option<Retained<NSView>> = unsafe { msg_send![super(self), hitTest: point] };
            self.past_holes(point, hit)
        }
    }
);

impl Holder {
    pub fn around(page: &NSView) -> anyhow::Result<Retained<Self>> {
        let main =
            MainThreadMarker::new().context("the conversation page needs the main thread")?;
        let parent =
            unsafe { page.superview() }.context("the conversation page has no window to be in")?;
        let holder = Self::alloc(main).set_ivars(RefCell::default());
        let holder: Retained<Self> =
            unsafe { msg_send![super(holder), initWithFrame: parent.bounds()] };
        holder.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        parent.addSubview(&holder);
        page.removeFromSuperview();
        holder.addSubview(page);
        page.setWantsLayer(true);
        route_key_equivalents(&parent);
        if let Some(content) = holder.window().and_then(|window| window.contentView()) {
            accessibility::include_pages(&content);
        }
        Ok(holder)
    }

    pub fn all_in(view: &NSView) -> Vec<Retained<Self>> {
        let inside = view.subviews().to_vec().into_iter();
        inside
            .flat_map(|view| match view.downcast::<Self>() {
                Ok(holder) => vec![holder],
                Err(view) => Self::all_in(&view),
            })
            .collect()
    }

    pub fn focused_page_in(view: &NSView) -> Option<Retained<NSView>> {
        let responder = view.window().and_then(|window| window.firstResponder())?;
        let focused = responder.downcast::<NSView>().ok()?;
        let holders = Self::all_in(view);
        let mut pages = holders.iter().filter_map(|holder| holder.visible_page());
        pages.find(|page| focused.isDescendantOf(page))
    }

    pub fn set_holes_in_page(&self, holes: Vec<CGRect>) {
        self.ivars().replace(holes);
    }

    fn page(&self) -> Option<Retained<NSView>> {
        self.subviews().firstObject()
    }

    pub fn visible_page(&self) -> Option<Retained<NSView>> {
        let page = self.page()?;
        (!page.isHiddenOrHasHiddenAncestor()).then_some(page)
    }

    pub fn visible_page_at(&self, in_window: CGPoint) -> Option<Retained<NSView>> {
        let here = self.convertPoint_fromView(in_window, None);
        self.visible_page()
            .filter(|page| area(page.frame()).has(here.x, here.y) && !self.is_in_hole(here))
    }

    fn past_holes(
        &self,
        point: CGPoint,
        hit: Option<Retained<NSView>>,
    ) -> Option<Retained<NSView>> {
        let own: &NSView = self;
        let hit = hit.filter(|view| !std::ptr::eq(&**view, own))?;
        let superview = unsafe { self.superview() };
        let here = self.convertPoint_fromView(point, superview.as_deref());
        (!self.is_in_hole(here)).then_some(hit)
    }

    fn is_in_hole(&self, here: CGPoint) -> bool {
        let Some(page) = self.page() else {
            return false;
        };
        let in_page = page.convertPoint_fromView(here, Some(self));
        let holes = self.ivars().borrow();
        let mut holes = holes.iter().map(|hole| area(*hole));
        holes.any(|hole| hole.has(in_page.x, in_page.y))
    }
}

fn route_key_equivalents(parent: &NSView) {
    let object: &AnyObject = parent;
    let method_sel = sel!(performKeyEquivalent:);
    let Some(current) = object
        .class()
        .instance_method(method_sel)
        .map(|method| method.implementation())
    else {
        return;
    };
    let ns_view_imp = NSView::class()
        .instance_method(method_sel)
        .map(|method| method.implementation());
    let replacement = unsafe { transmute::<PerformKeyEquivalent, Imp>(perform_key_equivalent) };
    if std::ptr::fn_addr_eq(current, replacement)
        || ns_view_imp.is_some_and(|imp| std::ptr::fn_addr_eq(current, imp))
    {
        return;
    }
    let Some(defining_class) = std::iter::successors(Some(object.class()), |c| c.superclass())
        .take_while(|c| {
            c.instance_method(method_sel)
                .is_some_and(|m| std::ptr::fn_addr_eq(m.implementation(), current))
        })
        .last()
    else {
        return;
    };
    let key = std::ptr::from_ref(defining_class) as usize;
    let mut originals = HOST_KEY_EQUIVALENTS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .expect("host key equivalent map lock poisoned");
    if originals.contains_key(&key) {
        return;
    }
    let Some(method) = defining_class.instance_method(method_sel) else {
        return;
    };
    unsafe {
        originals.insert(key, transmute::<Imp, PerformKeyEquivalent>(current));
        method.set_implementation(replacement);
    }
}

fn original_perform_key_equivalent(view: &NSView) -> Option<PerformKeyEquivalent> {
    let object: &AnyObject = view;
    let originals = HOST_KEY_EQUIVALENTS.get()?.lock().ok()?;
    std::iter::successors(Some(object.class()), |class: &&AnyClass| class.superclass()).find_map(
        |class| {
            originals
                .get(&(std::ptr::from_ref(class) as usize))
                .copied()
        },
    )
}

fn is_edit_key_equivalent(event: *mut AnyObject) -> bool {
    if event.is_null() {
        return false;
    }
    let kind: NSEventType = unsafe { msg_send![event, type] };
    if kind != NSEventType::KeyDown {
        return false;
    }
    let flags: NSEventModifierFlags = unsafe { msg_send![event, modifierFlags] };
    let relevant = flags.intersection(
        NSEventModifierFlags::Command
            | NSEventModifierFlags::Control
            | NSEventModifierFlags::Option
            | NSEventModifierFlags::Shift,
    );
    if relevant != NSEventModifierFlags::Command {
        return false;
    }
    let chars: Option<Retained<NSString>> =
        unsafe { msg_send![event, charactersIgnoringModifiers] };
    chars.is_some_and(|chars| {
        matches!(
            chars.to_string().to_ascii_lowercase().as_str(),
            "a" | "c" | "v" | "x"
        )
    })
}

unsafe extern "C-unwind" fn perform_key_equivalent(
    view: &NSView,
    method: Sel,
    event: *mut AnyObject,
) -> Bool {
    if Holder::focused_page_in(view).is_some() && is_edit_key_equivalent(event) {
        return Bool::NO;
    }
    let Some(original) = original_perform_key_equivalent(view) else {
        return Bool::NO;
    };
    unsafe { original(view, method, event) }
}

pub fn area(rect: CGRect) -> Area {
    Area {
        left: rect.origin.x,
        top: rect.origin.y,
        right: rect.origin.x + rect.size.width,
        bottom: rect.origin.y + rect.size.height,
    }
}
