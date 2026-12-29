use serde::Deserialize;

const SOURCES: &str = include_str!(concat!(env!("OUT_DIR"), "/conversation.map"));
const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(Deserialize)]
struct Sources {
    sections: [Section; 1],
}

#[derive(Deserialize)]
struct Section {
    offset: Place,
    map: Map,
}

#[derive(Clone, Copy, Deserialize)]
struct Place {
    line: usize,
    column: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Map {
    source_root: String,
    sources: Vec<String>,
    mappings: String,
}

#[must_use]
pub fn in_source(stack: &str) -> String {
    let Ok(Sources {
        sections: [section],
    }) = serde_json::from_str(SOURCES)
    else {
        return stack.to_owned();
    };
    let lines = stack.lines().map(|line| {
        let translated = translated(line, &section);
        translated.unwrap_or_else(|| line.to_owned())
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn translated(line: &str, section: &Section) -> Option<String> {
    let (inside, end) = match line.strip_suffix(')') {
        Some(inside) => (inside, ")"),
        None => (line, ""),
    };
    let mut parts = inside.rsplitn(3, ':');
    let column = parts.next()?.parse::<usize>().ok()?;
    let row = parts.next()?.parse::<usize>().ok()?;
    let before = parts.next()?;
    let url = before.rfind([' ', '(', '@']).map_or(0, |at| at + 1);
    let place = Place {
        line: row.checked_sub(1)?,
        column: column.checked_sub(1)?,
    };
    let source = section.source_of(place)?;
    Some(format!("{}{source}{end}", &before[..url]))
}

impl Section {
    fn source_of(&self, place: Place) -> Option<String> {
        let line = place.line.checked_sub(self.offset.line)?;
        let column = match line {
            0 => place.column.checked_sub(self.offset.column)?,
            _ => place.column,
        };
        let column = i64::try_from(column).ok()?;
        let [mut source, mut row, mut at] = [0; 3];
        for (here, segments) in self.map.mappings.split(';').enumerate().take(line + 1) {
            let mut starts = 0;
            let mut found = None;
            for segment in segments.split(',').filter(|segment| !segment.is_empty()) {
                let steps = numbers(segment)?;
                starts += steps.first()?;
                if let [_, by_source, by_row, by_column, ..] = steps[..] {
                    source += by_source;
                    row += by_row;
                    at += by_column;
                    if starts <= column {
                        found = Some((source, row, at));
                    }
                }
            }
            if here == line {
                let (source, row, at) = found?;
                let file = self.map.sources.get(usize::try_from(source).ok()?)?;
                let root = &self.map.source_root;
                return Some(format!("{root}{file}:{}:{}", row + 1, at + 1));
            }
        }
        None
    }
}

fn numbers(segment: &str) -> Option<Vec<i64>> {
    let (mut all, mut number, mut shift) = (vec![], 0_i64, 0_u32);
    for digit in segment.bytes() {
        let digit = DIGITS.iter().position(|known| *known == digit)?;
        let digit = i64::try_from(digit).ok()?;
        number |= (digit & 31).checked_shl(shift)?;
        shift += 5;
        if digit & 32 == 0 {
            all.push(if number & 1 == 1 {
                -(number >> 1)
            } else {
                number >> 1
            });
            (number, shift) = (0, 0);
        }
    }
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CONVERSATION;
    use std::{fs, path::Path};

    fn place_of(words: &str) -> (usize, usize) {
        let (at, _) = CONVERSATION.match_indices(words).next().unwrap();
        let before = &CONVERSATION[..at];
        let last = before.rsplit('\n').next().unwrap();
        (
            before.matches('\n').count() + 1,
            last.encode_utf16().count() + 1,
        )
    }

    fn line_at(source: &str) -> String {
        let mut parts = source.splitn(3, ':');
        let (file, row) = (parts.next().unwrap(), parts.next().unwrap());
        let root = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
        let text = fs::read_to_string(root.join(file)).unwrap();
        text.lines()
            .nth(row.parse::<usize>().unwrap() - 1)
            .unwrap()
            .to_owned()
    }

    #[test]
    fn a_place_in_the_page_is_the_line_that_was_written() {
        let in_the_middle = ("latestOf(helper){", "latestOf(helper: string)", "turns.ts");
        let nearly_last = ("\"ready\"", "post({ call: \"ready\", key", "main.ts");
        for (built, written, file) in [in_the_middle, nearly_last] {
            let (row, column) = place_of(built);
            let chromium = in_source(&format!(
                "    at Turns.x (http://meh.localhost/:{row}:{column})"
            ));
            let source = chromium
                .strip_prefix("    at Turns.x (")
                .and_then(|rest| rest.strip_suffix(')'))
                .unwrap();
            assert!(
                source.starts_with(&format!("web/conversation/src/{file}:")),
                "{source}"
            );
            assert!(line_at(source).contains(written), "{source}");
            assert_eq!(
                in_source(&format!("x@meh://page/:{row}:{column}")),
                format!("x@{source}")
            );
            assert_eq!(
                in_source(&format!("    at http://meh.localhost/:{row}:{column}")),
                format!("    at {source}")
            );
        }
    }

    #[test]
    fn what_isnt_in_the_script_stays_as_it_was() {
        let stack = "TypeError: no: 1:2\n    at Array.map (<anonymous>)\n    at http://meh.localhost/:1:1\n    at x (http://meh.localhost/:99999:1)";
        assert_eq!(in_source(stack), stack);
    }
}
