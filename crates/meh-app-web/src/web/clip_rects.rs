#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Area {
    #[cfg(any(target_os = "macos", test))]
    pub fn has(self, x: f64, y: f64) -> bool {
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }

    fn is_empty(self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    fn without(self, hole: Self) -> impl Iterator<Item = Self> {
        let hole = Self {
            left: hole.left.clamp(self.left, self.right),
            top: hole.top.clamp(self.top, self.bottom),
            right: hole.right.clamp(self.left, self.right),
            bottom: hole.bottom.clamp(self.top, self.bottom),
        };
        let pieces = if hole.is_empty() {
            [Some(self), None, None, None]
        } else {
            [
                Some(Self {
                    bottom: hole.top,
                    ..self
                }),
                Some(Self {
                    top: hole.bottom,
                    ..self
                }),
                Some(Self {
                    right: hole.left,
                    ..hole.beside(self)
                }),
                Some(Self {
                    left: hole.right,
                    ..hole.beside(self)
                }),
            ]
        };
        pieces
            .into_iter()
            .flatten()
            .filter(|piece| !piece.is_empty())
    }

    fn beside(self, whole: Self) -> Self {
        Self {
            left: whole.left,
            right: whole.right,
            ..self
        }
    }
}

pub fn around(whole: Area, holes: &[Area]) -> Vec<Area> {
    holes.iter().fold(vec![whole], |left, hole| {
        left.into_iter()
            .flat_map(|piece| piece.without(*hole))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn area(left: i32, top: i32, right: i32, bottom: i32) -> Area {
        Area {
            left: left as f64,
            top: top as f64,
            right: right as f64,
            bottom: bottom as f64,
        }
    }

    const PAGE: Area = area(0, 0, 40, 30);

    fn shows_all_but(holes: &[Area]) {
        let shown = around(PAGE, holes);
        for x in 0..40 {
            for y in 0..30 {
                let (x, y) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
                let times = shown.iter().filter(|piece| piece.has(x, y)).count();
                let is_cut = holes.iter().any(|hole| hole.has(x, y));
                assert_eq!(times, usize::from(!is_cut), "{x}, {y} in {shown:?}");
            }
        }
    }

    #[test]
    fn the_page_shows_everywhere_but_under_what_covers_it() {
        let composer = area(10, 22, 30, 28);
        shows_all_but(&[]);
        shows_all_but(&[composer]);
        shows_all_but(&[composer, area(5, 5, 15, 12)]);
    }

    #[test]
    fn things_on_top_of_each_other_still_hide_the_page() {
        let composer = area(10, 22, 30, 28);
        shows_all_but(&[composer, area(20, 15, 35, 25)]);
        shows_all_but(&[composer, composer]);
        shows_all_but(&[composer, area(12, 23, 14, 25)]);
    }

    #[test]
    fn what_reaches_past_the_page_cuts_only_the_page() {
        shows_all_but(&[area(-5, 20, 50, 60)]);
        shows_all_but(&[area(50, 50, 60, 60)]);
        assert!(around(PAGE, &[area(-1, -1, 41, 31)]).is_empty());
    }
}
