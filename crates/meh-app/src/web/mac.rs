use super::{
    around::{Area, around},
    holder::{Holder, area},
    *,
};
use objc2::rc::Retained;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGMutablePath;
use objc2_quartz_core::CAShapeLayer;
use wry::WebViewExtMacOS as _;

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
    let holder = Holder::around(&view.webview())?;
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
            self.holder.set_holes(in_holder);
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
        self.holder.set_holes(in_holder);
    }
}

pub fn start(_: &App) -> anyhow::Result<()> {
    Ok(())
}

pub fn copied_in_a_page() -> Option<Option<ClipboardItem>> {
    None
}
