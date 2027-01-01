use crate::zoom::zoom;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::LazyLock};

static FILE: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    let file = std::env::var_os("MEH_LOOK").filter(|_| cfg!(debug_assertions));
    file.map(PathBuf::from)
});

pub const PAGE: &str = r#"
if (window === top) {
  const key = location.hash.slice(1);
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
    const say = JSON.stringify({ look: names, key });
    if (say !== said) window.ipc.postMessage((said = say));
  }, 100);
}
"#;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Spot {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tab: Option<String>,
    #[serde(flatten)]
    place: Place,
}

#[derive(Clone, Default)]
pub struct InPage(Rc<RefCell<Vec<Spot>>>);

impl InPage {
    pub fn heard(&self, message: &Value) -> bool {
        let Some(names) = message.get("look").filter(|_| wanted()) else {
            return false;
        };
        self.are(Deserialize::deserialize(names).unwrap_or_default());
        DRAWN.with_borrow_mut(Drawn::write);
        true
    }

    fn are(&self, names: Vec<Spot>) {
        self.0.replace(names);
    }
}

pub struct PageAt {
    pub names: InPage,
    pub bounds: Option<Bounds<Pixels>>,
    pub tab: Option<String>,
}

impl PageAt {
    fn spots(&self) -> Vec<Spot> {
        let Some(bounds) = self.bounds else {
            return vec![];
        };
        let names = self.names.0.borrow();
        let here = names.iter().cloned().map(|spot| Spot {
            tab: self.tab.clone(),
            ..spot.moved(bounds.origin)
        });
        here.collect()
    }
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
    pages: Vec<PageAt>,
    corner: Point<Pixels>,
    zoom: f32,
    written: String,
}

thread_local!(static DRAWN: RefCell<Drawn> = RefCell::default());

impl Drawn {
    fn spots(&self) -> Vec<Spot> {
        let pages = self.pages.iter().flat_map(PageAt::spots);
        let all = pages.chain(self.window.iter().cloned());
        all.map(|spot| spot.zoomed(self.zoom).moved(self.corner))
            .collect()
    }

    fn write(&mut self) {
        let Some(file) = FILE.as_ref() else { return };
        let text = serde_json::to_string(&self.spots()).unwrap_or_default();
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
        self.aria_label(name.clone())
            .children(control(name.clone()))
            .children(spot(name))
    }
}

pub fn field(name: impl Into<SharedString>, field: impl IntoElement) -> Div {
    div().w_full().child(field).children(spot(name))
}

pub fn spot(name: impl Into<SharedString>) -> Option<impl IntoElement> {
    let name = name.into().to_string();
    cover(move |drawn, place| {
        let tab = None;
        drawn.window.push(Spot { name, tab, place });
    })
}

#[cfg(test)]
thread_local! {
    pub static ROOM: RefCell<Vec<(SharedString, [Bounds<Pixels>; 2])>> = RefCell::default();
    pub static CONTROLS: RefCell<Vec<(SharedString, [Bounds<Pixels>; 2])>> = RefCell::default();
}

#[cfg(all(test, target_os = "linux"))]
thread_local!(pub static LAST_DRAWN_VIEW: RefCell<Option<meh_proto::ui::View>> = RefCell::default());

#[cfg(test)]
pub fn room(name: SharedString) -> Option<impl IntoElement> {
    let placed = move |whole, window: &mut Window, _: &mut App| {
        let its = (name, [whole, window.content_mask().bounds]);
        ROOM.with_borrow_mut(|all| all.push(its));
    };
    Some(canvas(placed, |_, (), _, _| {}).absolute().inset_0())
}

#[cfg(test)]
fn control(name: SharedString) -> Option<impl IntoElement> {
    let placed = move |whole, window: &mut Window, _: &mut App| {
        let its = (name, [whole, window.content_mask().bounds]);
        CONTROLS.with_borrow_mut(|all| all.push(its));
    };
    Some(canvas(placed, |_, (), _, _| {}).absolute().inset_0())
}

#[cfg(not(test))]
fn control(_: SharedString) -> Option<Empty> {
    None
}

#[cfg(not(test))]
pub fn room(_: SharedString) -> Option<Empty> {
    None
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

pub fn tell(window: &Window, pages: Vec<PageAt>, cx: &App) {
    DRAWN.with_borrow_mut(|drawn| {
        drawn.pages = pages;
        drawn.zoom = zoom(cx);
        drawn.corner = window.bounds().origin;
        drawn.write();
    });
}

#[cfg(test)]
mod tests {
    use super::{Bounds, Drawn, InPage, PageAt, Pixels, Place, Spot, point, px, size};

    fn area(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    const TAB: &str = "plan.png";

    fn called(name: &str, x: f32, beyond: Option<[f32; 4]>) -> Spot {
        let at = [x, 10., 20., 20.];
        let (name, tab) = (name.to_owned(), None);
        let place = Place { at, beyond };
        Spot { name, tab, place }
    }

    fn shown(names: &InPage, x: f32, tab: Option<&str>) -> PageAt {
        PageAt {
            names: names.clone(),
            bounds: Some(area(x, 50., 400., 600.)),
            tab: tab.map(str::to_owned),
        }
    }

    fn drawn(pages: Vec<PageAt>) -> Vec<(String, Option<String>, f32)> {
        let drawn = Drawn {
            pages,
            zoom: 1.,
            ..Drawn::default()
        };
        let all = drawn.spots().into_iter();
        all.map(|spot| (spot.name, spot.tab, spot.place.at[0]))
            .collect()
    }

    #[test]
    fn each_page_has_its_names_in_its_own_place_while_it_shows() {
        let (thread, panel) = (InPage::default(), InPage::default());
        let both = || {
            drawn(vec![
                shown(&thread, 200., None),
                shown(&panel, 800., Some(TAB)),
            ])
        };
        let copy = |tab: Option<&str>, x| ("Copy".to_owned(), tab.map(str::to_owned), x);
        thread.are(vec![called("Copy", 5., None)]);
        panel.are(vec![called("Copy", 5., None)]);
        assert_eq!(both(), [copy(None, 205.), copy(Some(TAB), 805.)]);

        thread.are(vec![called("Copy", 6., None)]);
        assert_eq!(both(), [copy(None, 206.), copy(Some(TAB), 805.)]);

        panel.are(vec![called("Copy", 7., None)]);
        let hidden = PageAt {
            bounds: None,
            ..shown(&panel, 800., Some(TAB))
        };
        let without = drawn(vec![shown(&thread, 200., None), hidden]);
        assert_eq!(without, [copy(None, 206.)]);
        assert_eq!(both(), [copy(None, 206.), copy(Some(TAB), 807.)]);
        let alone = drawn(vec![shown(&panel, 200., Some(TAB))]);
        assert_eq!(alone, [copy(Some(TAB), 207.)]);
    }

    #[test]
    fn a_page_scrolls_where_it_is_on_a_screen_thats_zoomed() {
        let panel = InPage::default();
        panel.are(vec![called("Save", 5., Some([0., 0., 400., 600.]))]);
        let drawn = Drawn {
            pages: vec![shown(&panel, 800., Some(TAB))],
            zoom: 2.,
            corner: point(px(30.), px(40.)),
            ..Drawn::default()
        };
        let place = Place {
            at: [1640., 160., 40., 40.],
            beyond: Some([1630., 140., 800., 1200.]),
        };
        assert_eq!(drawn.spots()[0].place, place);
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
