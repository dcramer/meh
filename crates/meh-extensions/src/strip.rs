use std::{
    fmt::Display,
    sync::{Arc, Mutex},
};
use swc_common::{
    GLOBALS, Globals, SourceMap,
    errors::{DiagnosticBuilder, Emitter, Handler},
    sync::Lrc,
};
use swc_ts_fast_strip::{Options, operate};

#[derive(Clone, Default)]
struct Heard(Arc<Mutex<Option<String>>>);

struct Listener {
    heard: Heard,
    map: Lrc<SourceMap>,
    file: &'static str,
}

impl Emitter for Listener {
    fn emit(&mut self, trouble: &mut DiagnosticBuilder<'_>) {
        let words = trouble.message();
        let line = trouble
            .span
            .primary_span()
            .map(|span| self.map.lookup_char_pos(span.lo()).line);
        let words = line.map_or_else(|| words.clone(), |line| at_line(&words, self.file, line));
        self.heard.0.lock().unwrap().get_or_insert(words);
    }
}

pub const MAIN: &str = "main.ts";
pub const PAGE: &str = "view.ts";

pub fn at_line(words: &str, file: &str, line: impl Display) -> String {
    let words = words.trim().trim_end_matches('.');
    let has_one = |its: &&str| {
        its.rsplit_once(" (main.ts:")
            .is_some_and(|(_, line)| is_number(line))
    };
    match words.strip_suffix(')').filter(has_one) {
        Some(words) => format!("{words}, {file}:{line})"),
        None => format!("{words} ({file}:{line})"),
    }
}

fn is_number(line: &str) -> bool {
    line.bytes().all(|it| it.is_ascii_digit())
}

pub fn without_types(code: &str, file: &'static str) -> Result<String, String> {
    let map = Lrc::<SourceMap>::default();
    let heard = Heard::default();
    let listener = Listener {
        heard: heard.clone(),
        map: map.clone(),
        file,
    };
    let handler = Handler::with_emitter(true, false, Box::new(listener));
    let options = Options {
        module: Some(true),
        ..Options::default()
    };
    let stripped = GLOBALS.set(&Globals::new(), || {
        operate(&map, &handler, code.to_owned(), options)
    });
    stripped.map(|it| it.code).map_err(|error| {
        let heard = heard.0.lock().unwrap().take();
        heard.unwrap_or_else(|| error.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::extension::TEST;

    #[test]
    fn taking_types_out_moves_nothing() {
        let code = "import { type Thread } from \"meh\";\nconst a = (b: string) => b as unknown;\n";
        let plain = without_types(code, MAIN).unwrap();
        assert_eq!(plain.lines().count(), code.lines().count());
        assert_eq!(plain.find("=> b"), code.find("=> b"));
        assert!(
            !plain.contains("string") && !plain.contains("Thread"),
            "{plain}"
        );
    }

    #[test]
    fn a_mistake_says_its_line() {
        for file in [MAIN, TEST] {
            let wrong = without_types("const a = 1;\nconst b = ;\n", file).unwrap_err();
            assert!(wrong.ends_with(&format!(" ({file}:2)")), "{wrong}");
        }
    }
}
