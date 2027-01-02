use crate::{
    MODULE_PREFIX, VIRTUAL_ORIGIN, budget::InlineBudget, is_js_path, resolve_relative_path,
};
use std::collections::{BTreeMap, BTreeSet};

const LIVE_METHODS: &[&str] = &[
    "devices",
    "profiles",
    "projects",
    "spaces",
    "threads",
    "prs",
    "artifacts",
    "automations",
    "subscribe",
    "send",
    "openThread",
    "openArtifact",
    "openFile",
];

#[derive(Clone, Debug, PartialEq, Eq)]
enum TokKind {
    Ident,
    String,
    Punct,
    Other,
}

#[derive(Clone, Debug)]
struct Token {
    kind: TokKind,
    start: usize,
    end: usize,
}

pub(crate) fn rewrite_module(
    source: &str,
    from_file: &str,
    manifest: &BTreeMap<String, Vec<u8>>,
    budget: &InlineBudget,
) -> String {
    let tokens = tokenize(source);
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut replace = |start, end, text: String| {
        if budget.spend(text.len()) {
            edits.push((start, end, text));
        }
    };
    let mut i = 0;
    while i < tokens.len() && !budget.is_exceeded() {
        let word = &source[tokens[i].start..tokens[i].end];

        if tokens[i].kind == TokKind::Ident
            && word == "import"
            && i + 4 < tokens.len()
            && is_punct(source, &tokens[i + 1], ".")
            && is_ident(source, &tokens[i + 2], "meta")
            && is_punct(source, &tokens[i + 3], ".")
            && is_ident(source, &tokens[i + 4], "url")
        {
            let synthetic = serde_json::to_string(&format!("{VIRTUAL_ORIGIN}/{from_file}"))
                .unwrap_or_else(|_| format!("\"{VIRTUAL_ORIGIN}/{from_file}\""));
            replace(tokens[i].start, tokens[i + 4].end, synthetic);
            i += 5;
            continue;
        }

        if tokens[i].kind == TokKind::Ident
            && word == "import"
            && i + 2 < tokens.len()
            && is_punct(source, &tokens[i + 1], "(")
            && tokens[i + 2].kind == TokKind::String
        {
            let spec_tok = &tokens[i + 2];
            if let Some(rewritten) = rewrite_specifier(source, spec_tok, from_file, manifest) {
                replace(spec_tok.start, spec_tok.end, rewritten);
            }
            i += 3;
            continue;
        }

        if tokens[i].kind == TokKind::Ident
            && word == "import"
            && i + 1 < tokens.len()
            && tokens[i + 1].kind == TokKind::String
        {
            let spec_tok = &tokens[i + 1];
            if let Some(rewritten) = rewrite_specifier(source, spec_tok, from_file, manifest) {
                replace(spec_tok.start, spec_tok.end, rewritten);
            }
            i += 2;
            continue;
        }

        if tokens[i].kind == TokKind::Ident
            && (word == "import" || word == "export")
            && !prev_is_dot(source, &tokens, i)
        {
            let mut j = i + 1;
            let mut brace_depth = 0usize;
            while j < tokens.len() {
                let text = &source[tokens[j].start..tokens[j].end];
                if tokens[j].kind == TokKind::Punct {
                    if text == "{" {
                        brace_depth += 1;
                    } else if text == "}" {
                        brace_depth = brace_depth.saturating_sub(1);
                    } else if text == ";" && brace_depth == 0 {
                        break;
                    }
                }
                if brace_depth == 0
                    && tokens[j].kind == TokKind::Ident
                    && text == "from"
                    && j + 1 < tokens.len()
                    && tokens[j + 1].kind == TokKind::String
                {
                    let spec_tok = &tokens[j + 1];
                    if let Some(rewritten) =
                        rewrite_specifier(source, spec_tok, from_file, manifest)
                    {
                        replace(spec_tok.start, spec_tok.end, rewritten);
                    }
                    i = j + 2;
                    break;
                }
                if brace_depth == 0
                    && j == i + 1
                    && word == "export"
                    && tokens[j].kind == TokKind::Ident
                    && matches!(
                        text,
                        "default" | "const" | "let" | "var" | "function" | "async" | "class"
                    )
                {
                    break;
                }
                j += 1;
            }
            if j >= tokens.len() || i <= j {
                i += 1;
            }
            continue;
        }

        i += 1;
    }

    apply_edits(source, &edits)
}

pub(crate) fn collect_live_apis(source: &str, out: &mut BTreeSet<String>) {
    let tokens = tokenize(source);
    let mut i = 0;
    while i + 2 < tokens.len() {
        if tokens[i].kind == TokKind::Ident
            && &source[tokens[i].start..tokens[i].end] == "meh"
            && is_punct(source, &tokens[i + 1], ".")
            && tokens[i + 2].kind == TokKind::Ident
        {
            let method = &source[tokens[i + 2].start..tokens[i + 2].end];
            if LIVE_METHODS.contains(&method) {
                out.insert(format!("meh.{method}"));
            } else if method == "query" {
                out.insert("meh.query".to_owned());
            }
        }
        i += 1;
    }
}

pub(crate) fn bundle_uses_fetch(
    inline_scripts: &[&str],
    files: &BTreeMap<String, Vec<u8>>,
) -> bool {
    let check = |src: &str| {
        tokenize(src).iter().any(|tok| {
            tok.kind == TokKind::Ident
                && matches!(
                    &src[tok.start..tok.end],
                    "fetch" | "XMLHttpRequest" | "instantiateStreaming"
                )
        })
    };
    if inline_scripts.iter().any(|src| check(src)) {
        return true;
    }
    files
        .iter()
        .filter(|(p, _)| is_js_path(p))
        .any(|(_, b)| check(&String::from_utf8_lossy(b)))
}

fn rewrite_specifier(
    source: &str,
    tok: &Token,
    from_file: &str,
    manifest: &BTreeMap<String, Vec<u8>>,
) -> Option<String> {
    let raw = unquote_js_string(&source[tok.start..tok.end])?;
    let resolved = resolve_relative_path(from_file, &raw)?;
    if manifest.contains_key(&resolved) && is_js_path(&resolved) {
        serde_json::to_string(&format!("{MODULE_PREFIX}{resolved}")).ok()
    } else {
        None
    }
}

fn unquote_js_string(lit: &str) -> Option<String> {
    let bytes = lit.as_bytes();
    if bytes.len() < 2 {
        return None;
    }
    let quote = bytes[0];
    if (quote != b'\'' && quote != b'"') || bytes[bytes.len() - 1] != quote {
        return None;
    }
    let inner = &lit[1..lit.len() - 1];
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            let next = chars.next()?;
            match next {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '\\' | '\'' | '"' | '/' => out.push(next),
                _ => {
                    out.push('\\');
                    out.push(next);
                }
            }
        } else {
            out.push(c);
        }
    }
    Some(out)
}

fn prev_is_dot(source: &str, tokens: &[Token], idx: usize) -> bool {
    idx > 0 && is_punct(source, &tokens[idx - 1], ".")
}

fn is_punct(source: &str, tok: &Token, expected: &str) -> bool {
    tok.kind == TokKind::Punct && &source[tok.start..tok.end] == expected
}

fn is_ident(source: &str, tok: &Token, expected: &str) -> bool {
    tok.kind == TokKind::Ident && &source[tok.start..tok.end] == expected
}

fn apply_edits(source: &str, edits: &[(usize, usize, String)]) -> String {
    if edits.is_empty() {
        return source.to_owned();
    }
    let mut out = String::with_capacity(source.len());
    let mut cursor = 0;
    for (start, end, replacement) in edits {
        if *start >= cursor {
            out.push_str(&source[cursor..*start]);
            out.push_str(replacement);
            cursor = *end;
        }
    }
    out.push_str(&source[cursor..]);
    out
}

fn tokenize(src: &str) -> Vec<Token> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut tokens = Vec::new();
    let mut i = 0;
    let mut regex_allowed = true;
    let mut template_brace_stack: Vec<usize> = Vec::new();
    let mut brace_depth: usize = 0;

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }

        if b == b'\'' || b == b'"' {
            let start = i;
            let quote = b;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(len);
                } else if bytes[i] == quote {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            tokens.push(Token {
                kind: TokKind::String,
                start,
                end: i,
            });
            regex_allowed = false;
            continue;
        }

        if b == b'`' {
            i = skip_template_chunk(bytes, i + 1, &mut template_brace_stack, brace_depth);
            regex_allowed = false;
            continue;
        }

        if b == b'/' && regex_allowed {
            i += 1;
            let mut in_class = false;
            while i < len {
                match bytes[i] {
                    b'\\' => i = (i + 2).min(len),
                    b'[' => {
                        in_class = true;
                        i += 1;
                    }
                    b']' => {
                        in_class = false;
                        i += 1;
                    }
                    b'/' if !in_class => {
                        i += 1;
                        while i < len && bytes[i].is_ascii_alphabetic() {
                            i += 1;
                        }
                        break;
                    }
                    b'\n' => break,
                    _ => i += 1,
                }
            }
            tokens.push(Token {
                kind: TokKind::Other,
                start: i,
                end: i,
            });
            regex_allowed = false;
            continue;
        }

        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < len && is_ident_part(bytes[i]) {
                i += 1;
            }
            let word = &src[start..i];
            tokens.push(Token {
                kind: TokKind::Ident,
                start,
                end: i,
            });
            regex_allowed = matches!(
                word,
                "return"
                    | "throw"
                    | "case"
                    | "delete"
                    | "void"
                    | "typeof"
                    | "yield"
                    | "await"
                    | "in"
                    | "of"
                    | "instanceof"
                    | "new"
                    | "else"
            );
            continue;
        }

        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'_')) {
                i += 1;
            }
            tokens.push(Token {
                kind: TokKind::Other,
                start,
                end: i,
            });
            regex_allowed = false;
            continue;
        }

        if b == b'{' {
            brace_depth += 1;
            tokens.push(Token {
                kind: TokKind::Punct,
                start: i,
                end: i + 1,
            });
            i += 1;
            regex_allowed = true;
            continue;
        }
        if b == b'}' {
            if template_brace_stack.last().copied() == Some(brace_depth) {
                template_brace_stack.pop();
                i = skip_template_chunk(bytes, i + 1, &mut template_brace_stack, brace_depth);
                regex_allowed = false;
                continue;
            }
            brace_depth = brace_depth.saturating_sub(1);
            tokens.push(Token {
                kind: TokKind::Punct,
                start: i,
                end: i + 1,
            });
            i += 1;
            regex_allowed = true;
            continue;
        }

        let start = i;
        i += 1;
        tokens.push(Token {
            kind: TokKind::Punct,
            start,
            end: i,
        });
        regex_allowed = !matches!(b, b')' | b']');
    }

    tokens
}

fn skip_template_chunk(
    bytes: &[u8],
    mut i: usize,
    stack: &mut Vec<usize>,
    brace_depth: usize,
) -> usize {
    let len = bytes.len();
    while i < len {
        match bytes[i] {
            b'\\' => i = (i + 2).min(len),
            b'`' => return i + 1,
            b'$' if i + 1 < len && bytes[i + 1] == b'{' => {
                stack.push(brace_depth);
                return i + 2;
            }
            _ => i += 1,
        }
    }
    len
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$' || b >= 0x80
}

fn is_ident_part(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}
