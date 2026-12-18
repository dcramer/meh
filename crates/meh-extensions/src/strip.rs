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
}

impl Emitter for Listener {
    fn emit(&mut self, trouble: &mut DiagnosticBuilder<'_>) {
        let words = trouble.message();
        let line = trouble
            .span
            .primary_span()
            .map(|span| self.map.lookup_char_pos(span.lo()).line);
        let words = line.map_or_else(|| words.clone(), |line| at_line(&words, line));
        self.heard.0.lock().unwrap().get_or_insert(words);
    }
}

pub fn at_line(words: &str, line: impl Display) -> String {
    format!("{} (main.ts:{line})", words.trim_end_matches('.'))
}

pub fn without_types(code: &str) -> Result<String, String> {
    let map = Lrc::<SourceMap>::default();
    let heard = Heard::default();
    let listener = Listener {
        heard: heard.clone(),
        map: map.clone(),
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

    #[test]
    fn taking_types_out_moves_nothing() {
        let code = "import { type Thread } from \"meh\";\nconst a = (b: string) => b as unknown;\n";
        let plain = without_types(code).unwrap();
        assert_eq!(plain.lines().count(), code.lines().count());
        assert_eq!(plain.find("=> b"), code.find("=> b"));
        assert!(
            !plain.contains("string") && !plain.contains("Thread"),
            "{plain}"
        );
    }

    #[test]
    fn a_mistake_says_its_line() {
        let wrong = without_types("const a = 1;\nconst b = ;\n").unwrap_err();
        assert!(wrong.ends_with(" (main.ts:2)"), "{wrong}");
    }
}
