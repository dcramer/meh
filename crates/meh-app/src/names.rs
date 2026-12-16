//! What things are called, for screen readers and for `./dev look`.
//!
//! `./dev look` clicks "Continue", not a spot that moves with the next change. So the app
//! tells it where everything with a name was drawn. Only a debug build does, and only when
//! `MEH_LOOK` names a file to write it to.

use gpui_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{cell::RefCell, path::PathBuf, sync::LazyLock};

static FILE: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    let file = std::env::var_os("MEH_LOOK").filter(|_| cfg!(debug_assertions));
    file.map(PathBuf::from)
});

/// Has the conversation page say what its own controls are called.
pub const PAGE: &str = r#"
if (window === top) {
  let said = "";
  setInterval(() => {
    const names = [];
    for (const control of document.querySelectorAll("button, a[href], summary, input, textarea")) {
      const { x, y, width, height } = control.getBoundingClientRect();
      const words = control.getAttribute("aria-label") || control.textContent;
      const seen = width && height && y + height > 0 && y < innerHeight;
      if (seen) names.push({ name: words.replace(/\s+/g, " ").trim(), at: [x, y, width, height] });
    }
    const say = JSON.stringify({ look: names });
    if (say !== said) window.ipc.postMessage((said = say));
  }, 100);
}
"#;

/// Where something is: left, top, width and height.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Spot {
    name: String,
    at: [f32; 4],
}

#[derive(Default)]
struct Drawn {
    window: Vec<Spot>,
    page: Vec<Spot>,
    /// Where the page is, if it can be seen.
    region: Option<Bounds<Pixels>>,
    /// Where the window is on the screen.
    corner: Point<Pixels>,
    /// What's in the file, so it's only written when something moved.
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
        let all: Vec<_> = all.map(|spot| spot.moved(self.corner)).collect();
        let text = serde_json::to_string(&all).unwrap_or_default();
        // Whoever reads it never sees half of it.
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
    fn moved(mut self, by: Point<Pixels>) -> Self {
        self.at[0] = (self.at[0] + f32::from(by.x)).round();
        self.at[1] = (self.at[1] + f32::from(by.y)).round();
        self
    }
}

pub fn wanted() -> bool {
    FILE.is_some()
}

pub trait Named {
    /// Its words, or what it does if it only has a picture.
    fn named(self, name: impl Into<SharedString>) -> Self;
}

impl Named for Stateful<Div> {
    fn named(self, name: impl Into<SharedString>) -> Self {
        let name = name.into();
        self.aria_label(name.clone()).children(spot(name))
    }
}

/// A text field, which has its label already.
pub fn field(name: impl Into<SharedString>, field: impl IntoElement) -> Div {
    div().w_full().child(field).children(spot(name))
}

/// As big as the element it's put in, and as good as that having the name.
pub fn spot(name: impl Into<SharedString>) -> Option<impl IntoElement> {
    let name = name.into().to_string();
    cover(move |drawn, at| {
        if at[2] > 0. && at[3] > 0. {
            drawn.window.push(Spot { name, at });
        }
    })
}

/// For one that does nothing now. Then `./dev look` waits until it does.
pub fn off(is: bool) -> Option<impl IntoElement> {
    let forget = |drawn: &mut Drawn, at| drawn.window.retain(|spot| spot.at != at);
    is.then(|| cover(forget)).flatten()
}

fn cover(then: impl FnOnce(&mut Drawn, [f32; 4]) + 'static) -> Option<impl IntoElement> {
    FILE.as_ref()?;
    let placed = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
        // What's scrolled out of view can't be clicked.
        let seen = bounds.intersect(&window.content_mask().bounds);
        let (corner, size) = (seen.origin, seen.size);
        let at = [corner.x, corner.y, size.width, size.height].map(f32::from);
        DRAWN.with_borrow_mut(|drawn| then(drawn, at));
    };
    Some(canvas(placed, |_, (), _, _| {}).absolute().inset_0())
}

/// Before the window draws itself again.
pub fn forget() {
    DRAWN.with_borrow_mut(|drawn| drawn.window.clear());
}

/// Once everything in it has been placed.
pub fn tell(window: &Window, page: Option<Bounds<Pixels>>) {
    DRAWN.with_borrow_mut(|drawn| {
        drawn.region = page;
        drawn.corner = window.bounds().origin;
        drawn.write();
    });
}

/// Whether this message from the page was only about names.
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
