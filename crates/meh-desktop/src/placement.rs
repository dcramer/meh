use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screen {
    pub usable: Area,
    pub dpi: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shown {
    Normal,
    Snapped(Area),
    Maximized,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    pub normal: Area,
    pub shown: Shown,
    pub screen: Screen,
}

impl Area {
    fn width(self) -> i32 {
        self.right - self.left
    }

    fn height(self) -> i32 {
        self.bottom - self.top
    }

    fn overlaps(self, other: Self) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }

    fn distance(self, other: Self) -> i64 {
        let apart = |a: i32, b: i32, c: i32, d: i32| {
            (i64::from(a) + i64::from(b) - i64::from(c) - i64::from(d)).pow(2)
        };
        apart(self.left, self.right, other.left, other.right)
            + apart(self.top, self.bottom, other.top, other.bottom)
    }
}

impl Placement {
    pub fn on(self, screens: &[Screen]) -> Option<Self> {
        let seen = match self.shown {
            Shown::Snapped(area) => area,
            Shown::Normal | Shown::Maximized => self.normal,
        };
        let is_reachable = screens.iter().any(|screen| screen.usable.overlaps(seen));
        if is_reachable && screens.contains(&self.screen) {
            return Some(self);
        }
        let nearest = screens
            .iter()
            .min_by_key(|screen| screen.usable.distance(self.screen.usable))?;
        Some(self.moved_inside(*nearest))
    }

    fn moved_inside(self, screen: Screen) -> Self {
        let scale = f64::from(screen.dpi) / f64::from(self.screen.dpi.max(1));
        let scaled = |length: i32| (f64::from(length) * scale).round() as i32;
        let (from, to) = (self.screen.usable, screen.usable);
        let width = scaled(self.normal.width()).min(to.width());
        let height = scaled(self.normal.height()).min(to.height());
        let left = to.left + scaled(self.normal.left - from.left);
        let top = to.top + scaled(self.normal.top - from.top);
        let left = left.min(to.right - width).max(to.left);
        let top = top.min(to.bottom - height).max(to.top);
        Self {
            normal: Area {
                left,
                top,
                right: left + width,
                bottom: top + height,
            },
            shown: match self.shown {
                Shown::Normal | Shown::Snapped(_) => Shown::Normal,
                Shown::Maximized => Shown::Maximized,
            },
            screen,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{RngExt as _, SeedableRng as _, rngs::StdRng};

    const ROUNDS: u64 = 20_000;

    fn area(left: i32, top: i32, width: i32, height: i32) -> Area {
        Area {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    fn any_area(random: &mut StdRng) -> Area {
        area(
            random.random_range(-9000..9000),
            random.random_range(-5000..5000),
            random.random_range(136..4000),
            random.random_range(39..2500),
        )
    }

    fn any_screens(random: &mut StdRng) -> Vec<Screen> {
        let mut left = random.random_range(-4000..1);
        (0..random.random_range(1..4))
            .map(|_| {
                let width = random.random_range(1024..3841);
                let top = random.random_range(-500..500);
                let height = random.random_range(700..2161);
                let usable = area(left, top, width, height);
                left += width;
                let dpi = [96, 120, 144, 192][random.random_range(0..4)];
                Screen { usable, dpi }
            })
            .collect()
    }

    fn any_placement(random: &mut StdRng, screens: &[Screen]) -> Placement {
        Placement {
            normal: any_area(random),
            shown: match random.random_range(0..3) {
                0 => Shown::Normal,
                1 => Shown::Snapped(any_area(random)),
                _ => Shown::Maximized,
            },
            screen: screens[random.random_range(0..screens.len())],
        }
    }

    fn for_any(check: impl Fn(&mut StdRng)) {
        for seed in 0..ROUNDS {
            let seen = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                check(&mut StdRng::seed_from_u64(seed));
            }));
            assert!(seen.is_ok(), "seed {seed}");
        }
    }

    #[test]
    fn it_opens_exactly_where_it_was_while_that_screen_is_there() {
        for_any(|random| {
            let screens = any_screens(random);
            let kept = any_placement(random, &screens);
            let seen = match kept.shown {
                Shown::Snapped(area) => area,
                _ => kept.normal,
            };
            if screens.iter().any(|screen| screen.usable.overlaps(seen)) {
                assert_eq!(kept.on(&screens), Some(kept));
            }
        });
    }

    #[test]
    fn it_opens_all_inside_a_screen_once_its_own_is_gone() {
        for_any(|random| {
            let before = any_screens(random);
            let kept = any_placement(random, &before);
            let mut now = any_screens(random);
            now.retain(|screen| *screen != kept.screen);
            let Some(opened) = kept.on(&now) else {
                return assert!(now.is_empty());
            };
            let (inside, outside) = (opened.normal, opened.screen.usable);
            assert!(now.contains(&opened.screen));
            assert!(inside.left >= outside.left && inside.right <= outside.right);
            assert!(inside.top >= outside.top && inside.bottom <= outside.bottom);
            assert_eq!(
                kept.shown == Shown::Maximized,
                opened.shown == Shown::Maximized
            );
            assert_eq!(opened.on(&now), Some(opened), "it stays there");
        });
    }

    #[test]
    fn what_is_kept_reads_back_the_same() {
        for_any(|random| {
            let screens = any_screens(random);
            let kept = any_placement(random, &screens);
            let text = serde_json::to_string(&kept).unwrap();
            assert_eq!(serde_json::from_str::<Placement>(&text).unwrap(), kept);
        });
    }

    #[test]
    fn a_window_keeps_its_size_to_the_eye_on_a_sharper_screen() {
        let screen = |dpi, width, height| Screen {
            usable: area(0, 0, width, height),
            dpi,
        };
        let kept = Placement {
            normal: area(100, 50, 1200, 800),
            shown: Shown::Normal,
            screen: screen(96, 1920, 1040),
        };
        let opened = kept.on(&[screen(192, 3840, 2080)]).unwrap();
        assert_eq!(opened.normal, area(200, 100, 2400, 1600));
    }
}
