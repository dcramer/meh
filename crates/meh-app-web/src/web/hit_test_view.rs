use super::{accessibility, clip_rects::Area};
use anyhow::Context as _;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSResponder, NSView};
use objc2_core_foundation::{CGPoint, CGRect};
use objc2_foundation::NSObject;
use std::cell::RefCell;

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
        if let Some(content) = holder.window().and_then(|window| window.contentView()) {
            accessibility::include_pages(&content);
        }
        Ok(holder)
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

pub fn area(rect: CGRect) -> Area {
    Area {
        left: rect.origin.x,
        top: rect.origin.y,
        right: rect.origin.x + rect.size.width,
        bottom: rect.origin.y + rect.size.height,
    }
}
