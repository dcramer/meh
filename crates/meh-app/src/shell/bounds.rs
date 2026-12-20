use super::Role;
use gpui_kit::*;
use meh_desktop::prefs;

#[cfg(windows)]
mod native;

const USUAL: Size<Pixels> = size(px(1180.), px(780.));

pub struct Opening {
    pub bounds: WindowBounds,
    pub display: Option<DisplayId>,
}

impl Opening {
    pub fn new(role: Role, kept: &prefs::Window, cx: &App) -> Self {
        let kept_bounds = kept.bounds.filter(|_| role == Role::Main);
        let Some([x, y, width, height]) = kept_bounds.map(|sides| sides.map(px)) else {
            return Self {
                bounds: WindowBounds::Windowed(Bounds::centered(None, USUAL, cx)),
                display: None,
            };
        };
        let bounds = Bounds::new(point(x, y), size(width, height));
        let has_it = |display: &std::rc::Rc<dyn PlatformDisplay>| {
            cfg!(windows) && display.bounds().contains(&bounds.center())
        };
        let is_maximized = kept.maximized && kept.placement.is_none();
        Self {
            bounds: match is_maximized {
                true => WindowBounds::Maximized(bounds),
                false => WindowBounds::Windowed(bounds),
            },
            display: cx.displays().iter().find(|d| has_it(d)).map(|d| d.id()),
        }
    }
}

pub fn restore(kept: &prefs::Window, window: &Window, cx: &App) {
    #[cfg(windows)]
    if let Some(placement) = kept.placement {
        native::restore(placement, window, cx);
    }
    #[cfg(not(windows))]
    let _ = (kept, window, cx);
}

pub fn watch<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    keep: impl Fn(&mut V, &Window, &mut Context<V>) + Clone + 'static,
) -> Subscription {
    cx.observe_window_bounds(window, move |_, window, cx| {
        let keep = keep.clone();
        cx.spawn_in(window, async move |view, cx| {
            let _ = view.update_in(cx, |view, window, cx| keep(view, window, cx));
        })
        .detach();
    })
}

pub fn keep(kept: &mut prefs::Window, window: &Window) {
    #[cfg(windows)]
    {
        let Some(placement) = native::read(window) else {
            return;
        };
        kept.placement = Some(placement);
    }
    match window.window_bounds() {
        WindowBounds::Windowed(_) => {
            let Bounds { origin, size } = window.bounds();
            kept.bounds = Some([origin.x, origin.y, size.width, size.height].map(f32::from));
            kept.maximized = false;
        }
        WindowBounds::Maximized(_) => kept.maximized = true,
        WindowBounds::Fullscreen(_) => {}
    }
}
