use super::{
    around::{Area, around},
    *,
};
use anyhow::Context as _;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSResponder, NSView};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGMutablePath;
use objc2_foundation::NSObject;
use objc2_quartz_core::CAShapeLayer;
use std::cell::RefCell;
use wry::WebViewExtMacOS as _;

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MehPageHolder"]
    #[ivars = RefCell<Vec<CGRect>>]
    struct Holder;

    impl Holder {
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: CGPoint) -> Option<Retained<NSView>> {
            let hit: Option<Retained<NSView>> = unsafe { msg_send![super(self), hitTest: point] };
            self.past_holes(point, hit)
        }
    }
);

impl Holder {
    fn past_holes(
        &self,
        point: CGPoint,
        hit: Option<Retained<NSView>>,
    ) -> Option<Retained<NSView>> {
        let own: &NSView = self;
        let hit = hit.filter(|view| !std::ptr::eq(&**view, own))?;
        let superview = unsafe { self.superview() };
        let here = self.convertPoint_fromView(point, superview.as_deref());
        let in_hole = self
            .ivars()
            .borrow()
            .iter()
            .any(|hole| area(*hole).has(here.x, here.y));
        (!in_hole).then_some(hit)
    }
}

fn area(rect: CGRect) -> Area {
    Area {
        left: rect.origin.x,
        top: rect.origin.y,
        right: rect.origin.x + rect.size.width,
        bottom: rect.origin.y + rect.size.height,
    }
}

fn rect(area: Area) -> CGRect {
    CGRect::new(
        CGPoint::new(area.left, area.top),
        CGSize::new(area.right - area.left, area.bottom - area.top),
    )
}

pub struct Cutter {
    holder: Retained<Holder>,
}

pub fn take_down(drop: impl FnOnce()) {
    drop();
}

pub fn build(
    parent: &Parent,
    builder: WebViewBuilder<'_>,
    crashed: impl Fn() + 'static,
) -> anyhow::Result<(WebView, Cutter)> {
    let view = crashes::build(parent, builder, crashed)?;
    let page = view.webview();
    let main = MainThreadMarker::new().context("the conversation page needs the main thread")?;
    let parent =
        unsafe { page.superview() }.context("the conversation page has no window to be in")?;
    let holder = Holder::alloc(main).set_ivars(RefCell::default());
    let holder: Retained<Holder> =
        unsafe { msg_send![super(holder), initWithFrame: parent.bounds()] };
    holder.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    parent.addSubview(&holder);
    page.removeFromSuperview();
    holder.addSubview(&page);
    page.setWantsLayer(true);
    Ok((view, Cutter { holder }))
}

pub fn zoom(_: f32, zoom: f32) -> f64 {
    zoom.into()
}

impl Drop for Cutter {
    fn drop(&mut self) {
        self.holder.removeFromSuperview();
    }
}

impl Cutter {
    pub fn let_go(&self, view: &WebView) {
        let _ = view.focus_parent();
    }

    pub fn show(&self, view: &WebView, visible: bool, holes: &[(i32, i32, u32, u32)]) {
        let page = view.webview();
        page.setHidden(!visible);
        let frame = page.frame();
        let point = page.convertSizeFromBacking(CGSize::new(1.0, 1.0)).width;
        let in_holder: Vec<CGRect> = holes
            .iter()
            .map(|&(x, y, width, height)| {
                let size = CGSize::new(f64::from(width) * point, f64::from(height) * point);
                let top = f64::from(y) * point;
                let from_top = frame.origin.y + frame.size.height - top - size.height;
                let y = if self.holder.isFlipped() {
                    frame.origin.y + top
                } else {
                    from_top
                };
                CGRect::new(CGPoint::new(frame.origin.x + f64::from(x) * point, y), size)
            })
            .collect();
        let Some(layer) = page.layer() else {
            *self.holder.ivars().borrow_mut() = in_holder;
            return;
        };
        if in_holder.is_empty() {
            unsafe { layer.setMask(None) };
        } else {
            let bounds = layer.bounds();
            let in_page: Vec<Area> = in_holder
                .iter()
                .map(|hole| area(page.convertRect_fromView(*hole, Some(&self.holder))))
                .collect();
            let path = CGMutablePath::new();
            for shown in around(area(bounds), &in_page) {
                unsafe { CGMutablePath::add_rect(Some(&path), std::ptr::null(), rect(shown)) };
            }
            let mask = CAShapeLayer::new();
            mask.setFrame(bounds);
            mask.setPath(Some(&path));
            unsafe { layer.setMask(Some(&mask)) };
        }
        *self.holder.ivars().borrow_mut() = in_holder;
    }
}

pub fn start(_: &App) -> anyhow::Result<()> {
    Ok(())
}

pub fn copied_in_a_page() -> Option<Option<ClipboardItem>> {
    None
}
