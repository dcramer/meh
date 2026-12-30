use super::{
    clip_rects::{Area, around},
    hit_test_view::{Holder, area},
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
    pub fn focus(&self, view: &WebView) {
        let _ = view.focus();
    }

    pub fn let_go(&self, view: &WebView) {
        let _ = view.focus_parent();
    }

    pub fn show(&self, view: &WebView, visible: bool, holes: &[(i32, i32, u32, u32)]) {
        let page = view.webview();
        page.setHidden(!visible);
        let frame = page.frame();
        let point = page.convertSizeFromBacking(CGSize::new(1.0, 1.0)).width;
        let in_page: Vec<CGRect> = holes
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
                let in_holder =
                    CGRect::new(CGPoint::new(frame.origin.x + f64::from(x) * point, y), size);
                page.convertRect_fromView(in_holder, Some(&self.holder))
            })
            .collect();
        if let Some(layer) = page.layer() {
            let mask = (!in_page.is_empty()).then(|| {
                let bounds = layer.bounds();
                let holes: Vec<Area> = in_page.iter().copied().map(area).collect();
                let path = CGMutablePath::new();
                for shown in around(area(bounds), &holes) {
                    unsafe { CGMutablePath::add_rect(Some(&path), std::ptr::null(), rect(shown)) };
                }
                let mask = CAShapeLayer::new();
                mask.setFrame(bounds);
                mask.setPath(Some(&path));
                mask
            });
            unsafe { layer.setMask(mask.as_deref().map(|mask| &**mask)) };
        }
        self.holder.set_holes_in_page(in_page);
    }
}

pub fn start(_: &App) -> anyhow::Result<()> {
    Ok(())
}

pub fn copied_in_a_page() -> Option<Option<ClipboardItem>> {
    None
}

pub fn snapshot_png(
    view: &WebView,
    done: futures_channel::oneshot::Sender<Result<Vec<u8>, String>>,
) {
    use block2::RcBlock;
    use objc2::{MainThreadMarker, runtime::AnyObject};
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
    use objc2_foundation::{NSDictionary, NSError, NSNumber};
    use objc2_web_kit::WKSnapshotConfiguration;
    use std::cell::RefCell;

    let Some(mtm) = MainThreadMarker::new() else {
        let _ = done.send(Err("snapshot must run on the main thread".to_owned()));
        return;
    };
    let page = view.webview();
    let cfg = unsafe { WKSnapshotConfiguration::new(mtm) };
    let bounds = page.bounds().size;
    let max_dim = bounds.width.max(bounds.height);
    if max_dim > 1280.0 && bounds.width > 0.0 {
        let scaled_w = (bounds.width * (1280.0 / max_dim)).max(1.0);
        unsafe { cfg.setSnapshotWidth(Some(&NSNumber::new_f64(scaled_w))) };
    }
    let tx = RefCell::new(Some(done));
    let block = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
        let Some(tx) = tx.borrow_mut().take() else {
            return;
        };
        if !error.is_null() {
            let err = unsafe { &*error };
            let _ = tx.send(Err(err.localizedDescription().to_string()));
            return;
        }
        if image.is_null() {
            let _ = tx.send(Err("snapshot returned no image".to_owned()));
            return;
        }
        let image = unsafe { &*image };
        let Some(tiff) = image.TIFFRepresentation() else {
            let _ = tx.send(Err("failed to read snapshot TIFF data".to_owned()));
            return;
        };
        let Some(rep) = NSBitmapImageRep::imageRepWithData(&tiff) else {
            let _ = tx.send(Err("failed to decode snapshot bitmap".to_owned()));
            return;
        };
        let props: Retained<NSDictionary<_, AnyObject>> = NSDictionary::new();
        let png =
            unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &props) };
        let res = match png {
            Some(data) => Ok(data.to_vec()),
            None => Err("failed to encode snapshot PNG".to_owned()),
        };
        let _ = tx.send(res);
    });
    unsafe {
        page.takeSnapshotWithConfiguration_completionHandler(Some(&cfg), &block);
    }
}
