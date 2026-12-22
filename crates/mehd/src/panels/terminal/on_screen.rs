use crate::{runner::Replay, terminal::FIRST_SIZE};
use alacritty_terminal::{
    event::VoidListener,
    grid::Dimensions,
    index::{Column, Point},
    term::{
        Config, Term,
        cell::{Cell, Flags},
    },
    vte::ansi::Processor,
};

const LINES_BEFORE: usize = 200;
const MOST: usize = 16_000;

struct Size {
    rows: usize,
    columns: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

pub fn read(replay: &Replay) -> String {
    let (rows, columns) = replay.size.unwrap_or(FIRST_SIZE);
    let size = Size {
        rows: usize::from(rows.max(1)),
        columns: usize::from(columns.max(2)),
    };
    let config = Config {
        scrolling_history: LINES_BEFORE,
        ..Config::default()
    };
    let mut term = Term::new(config, &size, VoidListener);
    Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new()
        .advance(&mut term, &replay.bytes);
    hides_secrets(&mut term);
    let grid = term.grid();
    let from = Point::new(grid.topmost_line(), Column(0));
    let to = Point::new(grid.bottommost_line(), grid.last_column());
    let text = term.bounds_to_string(from, to);
    let lines: Vec<_> = text.lines().map(str::trim_end).collect();
    let text = lines.join("\n");
    let text = text.trim_end();
    match text.char_indices().rev().nth(MOST) {
        Some((from, _)) => format!("…{}", &text[from..]),
        None => text.to_owned(),
    }
}

fn hides_secrets(term: &mut Term<VoidListener>) {
    let hidden: Vec<_> = {
        let cells = term.grid().iter_from(Point::new(
            term.grid().topmost_line() - 1,
            term.grid().last_column(),
        ));
        cells
            .filter(|it| it.flags.contains(Flags::HIDDEN))
            .map(|it| it.point)
            .collect()
    };
    for at in hidden {
        let cell = &mut term.grid_mut()[at];
        let blank = Cell {
            flags: cell.flags & Flags::WRAPLINE,
            ..Cell::default()
        };
        *cell = blank;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shows(bytes: &str, size: (u16, u16)) -> String {
        read(&Replay {
            bytes: bytes.as_bytes().to_vec(),
            end: bytes.len() as u64,
            size: Some(size),
        })
    }

    #[test]
    fn it_reads_what_is_on_the_screen_and_not_how_it_got_there() {
        let progress = "\x1b[31mbuilding\x1b[0m 10%\r\x1b[2Kbuilding 100%\r\ndone 日本\r\n$ ";
        assert_eq!(shows(progress, FIRST_SIZE), "building 100%\ndone 日本\n$");
        let editor = "$ vim\r\n\x1b[?1049h\x1b[2J\x1b[Hfn main() {}";
        assert_eq!(shows(editor, (5, 40)), "fn main() {}");
        let secret = "key: \x1b[8mhunter2\x1b[0m!";
        assert_eq!(shows(secret, (5, 40)), "key:        !");
        assert_eq!(shows("\tgo\ta\r\nb", (5, 40)), "\tgo\ta\nb");
    }

    #[test]
    fn a_long_line_stays_one_and_what_scrolled_away_comes_along() {
        assert_eq!(shows("abcdefghijkl\r\nnext", (4, 5)), "abcdefghijkl\nnext");
        let many: String = (0..500).map(|n| format!("line {n}\r\n")).collect();
        let seen = shows(&many, (10, 40));
        assert!(seen.ends_with("line 499"));
        assert!(seen.contains("line 300\n") && !seen.contains("line 200\n"));
    }
}
