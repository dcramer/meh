use super::*;

fn all() -> impl Iterator<Item = (&'static str, ThemePalette)> {
    Theme::ALL
        .into_iter()
        .map(|theme| (theme.name(), ThemePalette::of(theme, true)))
}

#[test]
fn only_system_follows_the_computer() {
    for theme in Theme::ALL {
        let follows = ThemePalette::of(theme, true) != ThemePalette::of(theme, false);
        assert_eq!(follows, theme == Theme::System, "{}", theme.name());
    }
    assert_eq!(
        ThemePalette::of(Theme::System, true),
        ThemePalette::of(Theme::MehDark, false)
    );
    assert_eq!(
        ThemePalette::of(Theme::System, false),
        ThemePalette::of(Theme::MehLight, true)
    );
}

#[test]
fn what_you_point_at_never_looks_chosen() {
    for (name, ThemePalette { colours: its, .. }) in all() {
        for (ground, pointed, chosen) in [
            (its.rail, its.hover, its.pick),
            (its.composer, its.hover, its.pick),
            (its.ink, its.raise_2, its.raise_3),
            (
                its.pop,
                its.pop.under(its.button_tint, BUTTON),
                its.pop.under(its.button_tint, BUTTON_POINTED_AT),
            ),
        ] {
            assert!(ground.apart(pointed) > 0.02, "{name}: you can't see it");
            assert!(pointed.apart(chosen) > 0.02, "{name}: it looks chosen");
            assert!(ground.apart(pointed) < ground.apart(chosen), "{name}");
        }
    }
}

#[test]
fn words_can_be_read_on_every_ground() {
    for (name, ThemePalette { colours: its, .. }) in all() {
        let grounds = [
            (its.rail, 4.5),
            (its.composer, 4.5),
            (its.ink, 4.5),
            (its.panel, 4.5),
            (its.raise, 4.5),
            (its.raise_2, 4.5),
            (its.pop, 4.5),
            (its.pick, 4.),
            (its.raise_3, 4.),
        ];
        for (ground, least) in grounds {
            for words in [its.text, its.thread, its.yours, its.quiet, its.faint] {
                let found = words.contrast(ground);
                assert!(found >= least, "{name}: {words} on {ground} is {found}");
            }
        }
        for (words, ground) in [
            (its.added_text, its.added_row),
            (its.removed_text, its.removed_row),
            (its.text, its.added_row),
            (its.text, its.removed_row),
            (its.text, its.added_word),
            (its.text, its.removed_word),
            (its.ink, its.text),
            (its.ink, its.main),
            (its.code, its.raise),
        ] {
            let found = words.contrast(ground);
            assert!(found >= 4.5, "{name}: {words} on {ground} is {found}");
        }
        let rows_apart = its.added_row.apart(its.removed_row);
        assert!(
            rows_apart >= 0.025,
            "{name}: diff rows look alike ({rows_apart:.4})"
        );
        let added_word_apart = its.added_word.apart(its.added_row);
        assert!(
            added_word_apart >= 0.02,
            "{name}: added word highlight blends into row ({added_word_apart:.4})"
        );
        let removed_word_apart = its.removed_word.apart(its.removed_row);
        assert!(
            removed_word_apart >= 0.02,
            "{name}: removed word highlight blends into row ({removed_word_apart:.4})"
        );
        let apart = its.thread.contrast(its.quiet);
        assert!(
            apart >= 1.15,
            "{name}: what's beside looks as loud: {apart}"
        );
    }
}

#[test]
fn a_ground_can_be_told_from_what_it_is_on() {
    for (name, ThemePalette { colours: its, .. }) in all() {
        for (one, other, least) in [
            (its.rail, its.ink, 1.05),
            (its.panel, its.ink, 1.06),
            (its.raise, its.ink, 1.1),
            (its.raise_2, its.ink, 1.17),
            (its.raise_2, its.panel, 1.08),
            (its.composer, its.ink, 1.03),
            (its.line, its.pop, 1.2),
            (its.line, its.ink, 1.2),
            (its.line, its.composer, 1.2),
        ] {
            let found = one.contrast(other);
            assert!(found >= least, "{name}: {one} on {other} is {found}");
        }
    }
}

#[test]
fn a_button_stands_out_as_much_in_every_theme() {
    for (name, ThemePalette { colours: its, .. }) in all() {
        for ground in [its.ink, its.panel, its.pop, its.composer, its.raise] {
            let button = ground.under(its.button_tint, BUTTON);
            let pointed_at = ground.under(its.button_tint, BUTTON_POINTED_AT);
            let found = button.contrast(ground);
            assert!(
                (1.14..=1.3).contains(&found),
                "{name}: a button on {ground} is {found}"
            );
            let found = pointed_at.contrast(button);
            assert!(found >= 1.08, "{name}: {found} when pointed at");
            for (words, least) in [(its.text, 5.5), (its.quiet, 4.)] {
                let found = words.contrast(pointed_at);
                assert!(found >= least, "{name}: {words} on {pointed_at} is {found}");
            }
        }
        let main = its.main.contrast(its.ink);
        assert!((5.5..=10.6).contains(&main), "{name}: a main one is {main}");
        let off = its.faint.contrast(its.pop.under(its.button_tint, BUTTON));
        assert!(off >= 3.5, "{name}: one that's off is {off}");
    }
}

#[test]
fn for_panel_page_swaps_page_background_and_raised_ground() {
    for (name, look) in all() {
        let panel_look = look.for_panel_page();
        let style = panel_look.page_style();
        assert_eq!(
            style.get("--meh-background").map(String::as_str),
            Some(look.colours.panel.to_string().as_str()),
            "{name}"
        );
        assert_eq!(
            style.get("--meh-raised").map(String::as_str),
            Some(look.colours.ink.to_string().as_str()),
            "{name}"
        );
        assert_eq!(panel_look.colours.ink, look.colours.panel, "{name}");
    }
}

#[test]
fn a_ring_can_be_seen_but_is_dimmer_than_the_words() {
    for (name, ThemePalette { colours: its, .. }) in all() {
        for ground in [its.rail, its.pick, its.panel, its.raise, its.raise_3] {
            let ring = its.ring.contrast(ground);
            assert!(ring >= 3., "{name}: {ring} on {ground}");
            assert!(ring < its.faint.contrast(ground), "{name}: it's as loud");
        }
    }
}

#[test]
fn what_a_colour_means_can_be_seen_and_told_from_the_others() {
    for (name, ThemePalette { colours: its, .. }) in all() {
        let marks = [its.needs_you, its.failed, its.news];
        for (at, mark) in marks.into_iter().enumerate() {
            for ground in [its.ink, its.rail, its.panel] {
                let found = mark.contrast(ground);
                assert!(found >= 3., "{name}: {mark} on {ground} is {found}");
            }
            for other in &marks[at + 1..] {
                let apart = mark.apart(*other);
                assert!(apart >= 0.09, "{name}: {mark} looks like {other}: {apart}");
            }
        }
        for (one, other) in [(its.added, its.removed), (its.open, its.merged)] {
            assert!(one.apart(other) >= 0.09, "{name}: {one} looks like {other}");
        }
    }
}

#[test]
fn a_button_that_destroys_is_light_on_red_and_stands_out() {
    for (name, ThemePalette { colours: its, .. }) in all() {
        let (fill, words) = (its.danger, its.on_danger);
        let found = words.contrast(fill);
        assert!(found >= 4.5, "{name}: {words} on {fill} is {found}");
        assert!(
            fill.apart(its.pop) >= 0.15,
            "{name}: {fill} fades into {}",
            its.pop
        );
    }
}

#[test]
fn a_toast_can_be_read() {
    for (name, look) in all() {
        let its = look.other_way_round();
        assert_eq!(its.ink, look.colours.text, "{name}");
        for words in [its.text, its.quiet, its.failed] {
            let found = words.contrast(its.ink);
            assert!(found >= 4.5, "{name}: {words} on {} is {found}", its.ink);
        }
    }
}

#[test]
fn project_tints_can_be_read_on_every_theme() {
    for (name, ThemePalette { colours: its, .. }) in all() {
        for index in 0..6 {
            let (bg, fg) = its.project_tint(index);
            let contrast = fg.contrast(bg);
            assert!(
                contrast >= 4.5,
                "{name} tint {index}: {fg} on {bg} is {contrast}"
            );
            let from_pick = bg.apart(its.pick);
            assert!(
                from_pick >= 0.04,
                "{name} tint {index}: {bg} blends into pick {} ({from_pick:.4})",
                its.pick
            );
        }
    }
}

#[test]
fn a_terminal_can_be_read() {
    for (name, look) in all() {
        for ground in [look.colours.ink, look.colours.panel] {
            for colour in &look.terminal[1..8] {
                let found = colour.contrast(ground);
                assert!(found >= 4.5, "{name}: {colour} on {ground} is {found}");
            }
        }
    }
}

#[test]
fn syntax_tokens_can_be_read_on_every_diff_ground() {
    for (name, look) in all() {
        let its = look.colours;
        let grounds = [its.ink, its.panel, its.added_row, its.removed_row];
        let tokens = [
            look.syntax.keyword,
            look.syntax.string,
            look.syntax.number,
            look.syntax.type_name,
            look.syntax.comment,
        ];
        for ground in grounds {
            for token in tokens {
                let found = token.contrast(ground);
                assert!(found >= 4.5, "{name}: {token} on {ground} is {found}");
            }
        }
    }
}

#[test]
fn the_moon_is_drawn_in_light_and_the_sun_in_dark() {
    for (name, ThemePalette { moon, sun, .. }) in all() {
        assert!(moon.ground.is_dark() && !moon.ink.is_dark(), "{name}");
        assert!(!sun.ground.is_dark() && sun.ink.is_dark(), "{name}");
        assert!(sun.ground.contrast(sun.ink) >= 4.5, "{name}");
        assert!(moon.ground.contrast(moon.ink) >= 7., "{name}");
    }
}
