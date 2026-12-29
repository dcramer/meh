use gpui_kit::*;
use meh_client::{
    credits::{Cloth, Shirt, Size},
    theme::Colour,
};

const RAIL: f32 = 2.;

pub fn rail(shirt: Size, Colour(colour): Colour) -> Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .top(px(shirt.rail - RAIL / 2.))
        .h(px(RAIL))
        .rounded(px(RAIL / 2.))
        .bg(rgb(colour))
}

pub fn shirt(it: &Shirt, of: Size) -> impl IntoElement + use<> {
    let cloth = it.cloth.clone();
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            for piece in &cloth {
                if let Some(path) = cut(piece, bounds.origin) {
                    window.paint_path(path, rgb(piece.colour.0));
                }
            }
        },
    )
    .w(px(of.width))
    .h(px(of.height))
}

fn cut(piece: &Cloth, from: Point<Pixels>) -> Option<Path> {
    let mut path = match piece.width {
        None => PathBuilder::fill(),
        Some(width) => {
            PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(StrokeOptions {
                line_width: width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            }))
        }
    };
    let mut words = piece.path.split_whitespace();
    while let Some(does) = words.next() {
        let mut next = || {
            let mut number = || words.next()?.parse::<f32>().ok().map(px);
            Some(from + point(number()?, number()?))
        };
        match does {
            "M" => path.move_to(next()?),
            "L" => path.line_to(next()?),
            "Q" => {
                let bend = next()?;
                path.curve_to(next()?, bend);
            }
            "C" => {
                let bends = (next()?, next()?);
                path.cubic_bezier_to(next()?, bends.0, bends.1);
            }
            "Z" => path.close(),
            _ => return None,
        }
    }
    path.build().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::{
        credits::credits,
        theme::{Theme, ThemePalette},
    };
    use std::prelude::v1::test;

    #[test]
    fn every_piece_of_every_shirt_can_be_cut() {
        for theme in [Theme::MehDark, Theme::MehLight] {
            for shirt in credits(&ThemePalette::of(theme, true)).wardrobe {
                for piece in &shirt.cloth {
                    assert!(cut(piece, Point::default()).is_some(), "{}", piece.path);
                }
            }
        }
    }
}
