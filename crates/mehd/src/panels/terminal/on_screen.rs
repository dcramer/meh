use crate::runner::Replay;
use alacritty_terminal::{
    event::VoidListener,
    grid::Dimensions,
    index::{Column, Line},
    term::{Config, Term, cell::Flags},
    vte::ansi::Processor,
};

const LINES_BEFORE: usize = 200;
const MOST: usize = 16_000;
const USUAL: (u16, u16) = (24, 80);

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
    let (rows, columns) = replay.size.unwrap_or(USUAL);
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
    let text = text_of(&term, &size);
    let text = text.trim_end();
    match text.char_indices().rev().nth(MOST) {
        Some((from, _)) => format!("…{}", &text[from..]),
        None => text.to_owned(),
    }
}

fn text_of(term: &Term<VoidListener>, size: &Size) -> String {
    let grid = term.grid();
    let first = grid.topmost_line().0;
    let last = grid.bottommost_line().0;
    let mut text = String::new();
    for line in first..=last {
        let row = &grid[Line(line)];
        let mut words = String::new();
        for column in 0..size.columns {
            let cell = &row[Column(column)];
            let is_padding = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
            if cell.flags.intersects(is_padding) {
                continue;
            }
            match cell.flags.contains(Flags::HIDDEN) {
                true => words.push(' '),
                false => {
                    words.push(cell.c);
                    words.extend(cell.zerowidth().into_iter().flatten());
                }
            }
        }
        let goes_on = row[Column(size.columns - 1)]
            .flags
            .contains(Flags::WRAPLINE);
        match goes_on {
            true => text.push_str(&words),
            false => {
                text.push_str(words.trim_end());
                text.push('\n');
            }
        }
    }
    text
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
        assert_eq!(shows(progress, (24, 80)), "building 100%\ndone 日本\n$");
        let editor = "$ vim\r\n\x1b[?1049h\x1b[2J\x1b[Hfn main() {}";
        assert_eq!(shows(editor, (5, 40)), "fn main() {}");
        let secret = "key: \x1b[8mhunter2\x1b[0m!";
        assert_eq!(shows(secret, (5, 40)), "key:        !");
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
