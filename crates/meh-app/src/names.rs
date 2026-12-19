use crate::zoom::zoom;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{cell::RefCell, path::PathBuf, sync::LazyLock};

static FILE: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    let file = std::env::var_os("MEH_LOOK").filter(|_| cfg!(debug_assertions));
    file.map(PathBuf::from)
});

pub const PAGE: &str = r#"
if (window === top) {
  let said = "";
  setInterval(() => {
    const names = [];
    for (const control of document.querySelectorAll("button, a[href], [role=link], summary, input, textarea")) {
      const { x, y, width, height } = control.getBoundingClientRect();
      const words = control.getAttribute("aria-label") || control.textContent;
      if (!width || !height) continue;
      const isSeen = y + height > 0 && y < innerHeight;
      const beyond = isSeen ? {} : { beyond: [0, 0, innerWidth, innerHeight] };
      names.push({ name: words.replace(/\s+/g, " ").trim(), at: [x, y, width, height], ...beyond });
    }
    const say = JSON.stringify({ look: names });
    if (say !== said) window.ipc.postMessage((said = say));
  }, 100);
}
"#;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Spot {
    name: String,
    #[serde(flatten)]
    place: Place,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Place {
    at: [f32; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    beyond: Option<[f32; 4]>,
}

#[derive(Default)]
struct Drawn {
    window: Vec<Spot>,
    page: Vec<Spot>,
    region: Option<Bounds<Pixels>>,
    corner: Point<Pixels>,
    zoom: f32,
    written: String,
}

thread_local!(static DRAWN: RefCell<Drawn> = RefCell::default());

impl Drawn {
    fn write(&mut self) {
        let Some(file) = FILE.as_ref() else { return };
        let page = self.region.iter().flat_map(|region| {
            let inside = self.page.iter().cloned();
            inside.map(|spot| spot.moved(region.origin))
        });
        let all = page.chain(self.window.iter().cloned());
        let all: Vec<_> = all
            .map(|spot| spot.zoomed(self.zoom).moved(self.corner))
            .collect();
        let text = serde_json::to_string(&all).unwrap_or_default();
        let half = file.with_extension("half");
        if text != self.written
            && std::fs::write(&half, &text).is_ok()
            && std::fs::rename(&half, file).is_ok()
        {
            self.written = text;
        }
    }
}

impl Spot {
    fn zoomed(mut self, zoom: f32) -> Self {
        let Place { at, beyond } = &mut self.place;
        for area in [Some(at), beyond.as_mut()].into_iter().flatten() {
            *area = area.map(|side| side * zoom);
        }
        self
    }

    fn moved(mut self, by: Point<Pixels>) -> Self {
        let Place { at, beyond } = &mut self.place;
        for area in [Some(at), beyond.as_mut()].into_iter().flatten() {
            area[0] = (area[0] + f32::from(by.x)).round();
            area[1] = (area[1] + f32::from(by.y)).round();
        }
        self
    }
}

const ENOUGH_TO_POINT_AT: Pixels = px(4.);

impl Place {
    fn of(whole: Bounds<Pixels>, view: Bounds<Pixels>) -> Option<Self> {
        let is_real = |area: &Bounds<Pixels>| area.size.width > px(0.) && area.size.height > px(0.);
        let seen = whole.intersect(&view);
        let can_be_pointed_at = seen.size.height >= whole.size.height.min(ENOUGH_TO_POINT_AT);
        if is_real(&seen) && can_be_pointed_at {
            return Some(Self {
                at: sides(seen),
                beyond: None,
            });
        }
        let is_in_the_column = whole.left() < view.right() && whole.right() > view.left();
        let can_scroll_to_it = is_real(&whole) && is_real(&view) && is_in_the_column;
        can_scroll_to_it.then(|| Self {
            at: sides(whole),
            beyond: Some(sides(view)),
        })
    }
}

fn sides(area: Bounds<Pixels>) -> [f32; 4] {
    let (corner, size) = (area.origin, area.size);
    [corner.x, corner.y, size.width, size.height].map(f32::from)
}

pub fn wanted() -> bool {
    FILE.is_some()
}

pub trait Named {
    fn named(self, name: impl Into<SharedString>) -> Self;
}

impl Named for Stateful<Div> {
    fn named(self, name: impl Into<SharedString>) -> Self {
        let name = name.into();
        self.aria_label(name.clone()).children(spot(name))
    }
}

pub fn field(name: impl Into<SharedString>, field: impl IntoElement) -> Div {
    div().w_full().child(field).children(spot(name))
}

pub fn spot(name: impl Into<SharedString>) -> Option<impl IntoElement> {
    let name = name.into().to_string();
    cover(move |drawn, place| drawn.window.push(Spot { name, place }))
}

pub fn off(is: bool) -> Option<impl IntoElement> {
    let forget = |drawn: &mut Drawn, place| drawn.window.retain(|spot| spot.place != place);
    is.then(|| cover(forget)).flatten()
}

fn cover(then: impl FnOnce(&mut Drawn, Place) + 'static) -> Option<impl IntoElement> {
    FILE.as_ref()?;
    let placed = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
        if let Some(place) = Place::of(bounds, window.content_mask().bounds) {
            DRAWN.with_borrow_mut(|drawn| then(drawn, place));
        }
    };
    Some(canvas(placed, |_, (), _, _| {}).absolute().inset_0())
}

pub fn forget() {
    DRAWN.with_borrow_mut(|drawn| drawn.window.clear());
}

pub fn tell(window: &Window, page: Option<Bounds<Pixels>>, cx: &App) {
    DRAWN.with_borrow_mut(|drawn| {
        drawn.region = page;
        drawn.zoom = zoom(cx);
        drawn.corner = window.bounds().origin;
        drawn.write();
    });
}

pub fn heard(message: &Value) -> bool {
    let Some(names) = message.get("look").filter(|_| wanted()) else {
        return false;
    };
    DRAWN.with_borrow_mut(|drawn| {
        drawn.page = Deserialize::deserialize(names).unwrap_or_default();
        drawn.write();
    });
    true
}

#[cfg(test)]
mod tests {
    use super::{Bounds, Pixels, Place, point, px, size};

    fn area(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[test]
    fn whats_further_down_says_where_to_scroll() {
        let view = area(200., 50., 600., 400.);
        let place = |x, y| Place::of(area(x, y, 100., 30.), view);
        let seen = |at| Some(Place { at, beyond: None });
        assert_eq!(place(300., 100.), seen([300., 100., 100., 30.]));
        assert_eq!(place(300., 440.), seen([300., 440., 100., 10.]), "cut off");
        let below = Place {
            at: [300., 900., 100., 30.],
            beyond: Some([200., 50., 600., 400.]),
        };
        assert_eq!(place(300., 900.), Some(below));
        let sliver = place(300., 449.4).unwrap();
        assert!(sliver.beyond.is_some(), "its middle rounds to outside");
        assert_eq!(
            place(900., 900.),
            None,
            "beside it, so scrolling won't help"
        );
        let shut = area(200., 50., 600., 0.);
        assert_eq!(Place::of(area(300., 60., 100., 30.), shut), None);
    }
}
