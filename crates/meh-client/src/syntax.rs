const MAX_HIGHLIGHT_BYTES: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Key,
    Code,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub start: usize,
    pub end: usize,
    pub kind: TokenKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Plain,
    Rust,
    JavaScript,
    Python,
    Swift,
    Kotlin,
    Go,
    C,
    Json,
    Yaml,
    Toml,
    Css,
    Html,
    Shell,
    Sql,
    Markdown,
}

impl Language {
    pub fn from_path(path: &str) -> Self {
        let name = path.rsplit('/').next().unwrap_or(path);
        let lower = name.to_ascii_lowercase();
        if matches!(lower.as_str(), "makefile" | "dockerfile") {
            return Self::Shell;
        }
        let ext = lower.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
        Self::from_name(ext)
    }

    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "rs" | "rust" => Self::Rust,
            "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "javascript"
            | "typescript" => Self::JavaScript,
            "py" | "pyi" | "python" => Self::Python,
            "swift" => Self::Swift,
            "kt" | "kts" | "kotlin" | "java" => Self::Kotlin,
            "go" | "golang" => Self::Go,
            "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "m" | "mm" => Self::C,
            "json" | "jsonc" => Self::Json,
            "yml" | "yaml" => Self::Yaml,
            "toml" => Self::Toml,
            "css" | "scss" | "less" => Self::Css,
            "html" | "htm" | "xml" | "svg" => Self::Html,
            "sh" | "bash" | "zsh" | "fish" | "shell" => Self::Shell,
            "sql" => Self::Sql,
            "md" | "mdx" | "markdown" => Self::Markdown,
            _ => Self::Plain,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct State {
    in_block_comment: bool,
    markdown_fence: Option<Language>,
}

pub fn highlight_line(language: Language, line: &str, state: &mut State) -> Vec<Token> {
    if line.is_empty() || line.len() > MAX_HIGHLIGHT_BYTES {
        return Vec::new();
    }
    match language {
        Language::Plain => Vec::new(),
        Language::Markdown => highlight_markdown(line, state),
        Language::Json => highlight_json(line),
        Language::Yaml => highlight_yaml(line),
        Language::Toml => highlight_toml(line),
        Language::Html => highlight_html(line),
        Language::Css => highlight_code(line, Language::Css, state),
        other => highlight_code(line, other, state),
    }
}

fn highlight_markdown(line: &str, state: &mut State) -> Vec<Token> {
    let trimmed = line.trim_start();
    if let Some(rest) = trimmed
        .strip_prefix("```")
        .or_else(|| trimmed.strip_prefix("~~~"))
    {
        if state.markdown_fence.is_some() {
            state.markdown_fence = None;
        } else {
            let lang_name = rest.split_whitespace().next().unwrap_or("");
            state.markdown_fence = Some(Language::from_name(lang_name));
        }
        return vec![Token {
            start: 0,
            end: line.len(),
            kind: TokenKind::Comment,
        }];
    }
    if let Some(inner) = state.markdown_fence {
        let mut inner_state = State::default();
        return highlight_line(inner, line, &mut inner_state);
    }
    if trimmed.starts_with('#') {
        return vec![Token {
            start: 0,
            end: line.len(),
            kind: TokenKind::Keyword,
        }];
    }
    let mut tokens = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i] != b'`' {
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
                tokens.push(Token {
                    start,
                    end: i,
                    kind: TokenKind::Code,
                });
            }
        } else {
            i += 1;
        }
    }
    tokens
}

fn highlight_json(line: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                let start = i;
                i = scan_quoted(bytes, i, b'"');
                let mut look = i;
                while look < bytes.len() && bytes[look].is_ascii_whitespace() {
                    look += 1;
                }
                let kind = if look < bytes.len() && bytes[look] == b':' {
                    TokenKind::Key
                } else {
                    TokenKind::String
                };
                tokens.push(Token {
                    start,
                    end: i,
                    kind,
                });
            }
            b'-' | b'0'..=b'9' => {
                let start = i;
                if bytes[i] == b'-' && !(i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit()) {
                    i += 1;
                    continue;
                }
                i = scan_number(bytes, i);
                tokens.push(Token {
                    start,
                    end: i,
                    kind: TokenKind::Number,
                });
            }
            b'a'..=b'z' => {
                let start = i;
                i = scan_ident(bytes, i);
                if matches!(&line[start..i], "true" | "false" | "null") {
                    tokens.push(Token {
                        start,
                        end: i,
                        kind: TokenKind::Keyword,
                    });
                }
            }
            _ => i += 1,
        }
    }
    tokens
}

fn highlight_yaml(line: &str) -> Vec<Token> {
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') {
        return vec![Token {
            start: line.len() - trimmed.len(),
            end: line.len(),
            kind: TokenKind::Comment,
        }];
    }
    let mut tokens = Vec::new();
    if let Some(colon) = line.find(':') {
        let key_part = &line[..colon];
        let trimmed_key = key_part.trim_start_matches([' ', '-']);
        let key_start = key_part.len() - trimmed_key.len();
        if !trimmed_key.is_empty() && !trimmed_key.contains('"') && !trimmed_key.contains('\'') {
            tokens.push(Token {
                start: key_start,
                end: colon,
                kind: TokenKind::Key,
            });
            highlight_value_tail(line, colon + 1, b'#', &mut tokens);
            return tokens;
        }
    }
    highlight_value_tail(line, 0, b'#', &mut tokens);
    tokens
}

fn highlight_toml(line: &str) -> Vec<Token> {
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();
    if trimmed.starts_with('#') {
        return vec![Token {
            start: indent,
            end: line.len(),
            kind: TokenKind::Comment,
        }];
    }
    if trimmed.starts_with('[') && trimmed.trim_end().ends_with(']') {
        return vec![Token {
            start: indent,
            end: line.trim_end().len(),
            kind: TokenKind::Type,
        }];
    }
    let mut tokens = Vec::new();
    if let Some(eq) = line.find('=') {
        let key_end = line[..eq].trim_end().len();
        if key_end > indent {
            tokens.push(Token {
                start: indent,
                end: key_end,
                kind: TokenKind::Key,
            });
        }
        highlight_value_tail(line, eq + 1, b'#', &mut tokens);
        return tokens;
    }
    highlight_value_tail(line, 0, b'#', &mut tokens);
    tokens
}

fn highlight_value_tail(line: &str, from: usize, comment_byte: u8, tokens: &mut Vec<Token>) {
    let bytes = line.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == comment_byte {
            tokens.push(Token {
                start: i,
                end: bytes.len(),
                kind: TokenKind::Comment,
            });
            return;
        }
        if byte == b'"' || byte == b'\'' {
            let start = i;
            i = scan_quoted(bytes, i, byte);
            tokens.push(Token {
                start,
                end: i,
                kind: TokenKind::String,
            });
        } else if byte.is_ascii_digit() {
            let start = i;
            i = scan_number(bytes, i);
            tokens.push(Token {
                start,
                end: i,
                kind: TokenKind::Number,
            });
        } else if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = i;
            i = scan_ident(bytes, i);
            if matches!(&line[start..i], "true" | "false" | "null") {
                tokens.push(Token {
                    start,
                    end: i,
                    kind: TokenKind::Keyword,
                });
            }
        } else {
            i += 1;
        }
    }
}

fn highlight_html(line: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"<!--") {
            let start = i;
            let end = line[i..].find("-->").map_or(bytes.len(), |at| i + at + 3);
            tokens.push(Token {
                start,
                end,
                kind: TokenKind::Comment,
            });
            i = end;
        } else if bytes[i] == b'<' {
            i += 1;
            if i < bytes.len() && bytes[i] == b'/' {
                i += 1;
            }
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'-' | b'_' | b':'))
            {
                i += 1;
            }
            if i > start {
                tokens.push(Token {
                    start,
                    end: i,
                    kind: TokenKind::Keyword,
                });
            }
            while i < bytes.len() && bytes[i] != b'>' {
                if bytes[i] == b'"' || bytes[i] == b'\'' {
                    let s = i;
                    i = scan_quoted(bytes, i, bytes[i]);
                    tokens.push(Token {
                        start: s,
                        end: i,
                        kind: TokenKind::String,
                    });
                } else if bytes[i].is_ascii_alphabetic() {
                    let s = i;
                    while i < bytes.len()
                        && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'-' | b'_'))
                    {
                        i += 1;
                    }
                    tokens.push(Token {
                        start: s,
                        end: i,
                        kind: TokenKind::Key,
                    });
                } else {
                    i += 1;
                }
            }
        } else {
            i += 1;
        }
    }
    tokens
}

fn highlight_code(line: &str, language: Language, state: &mut State) -> Vec<Token> {
    let mut tokens = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;

    if state.in_block_comment {
        if let Some(end) = line.find("*/") {
            let end = end + 2;
            tokens.push(Token {
                start: 0,
                end,
                kind: TokenKind::Comment,
            });
            state.in_block_comment = false;
            i = end;
        } else {
            tokens.push(Token {
                start: 0,
                end: bytes.len(),
                kind: TokenKind::Comment,
            });
            return tokens;
        }
    }

    let hash_comments = matches!(language, Language::Python | Language::Shell);
    let dash_comments = matches!(language, Language::Sql);
    let slash_comments = !hash_comments && !dash_comments;

    while i < bytes.len() {
        let byte = bytes[i];
        if slash_comments && bytes[i..].starts_with(b"//") {
            tokens.push(Token {
                start: i,
                end: bytes.len(),
                kind: TokenKind::Comment,
            });
            break;
        }
        if slash_comments && bytes[i..].starts_with(b"/*") {
            let start = i;
            if let Some(end) = line[i + 2..].find("*/") {
                let end = i + 2 + end + 2;
                tokens.push(Token {
                    start,
                    end,
                    kind: TokenKind::Comment,
                });
                i = end;
            } else {
                tokens.push(Token {
                    start,
                    end: bytes.len(),
                    kind: TokenKind::Comment,
                });
                state.in_block_comment = true;
                break;
            }
            continue;
        }
        if hash_comments && byte == b'#' {
            tokens.push(Token {
                start: i,
                end: bytes.len(),
                kind: TokenKind::Comment,
            });
            break;
        }
        if dash_comments && bytes[i..].starts_with(b"--") {
            tokens.push(Token {
                start: i,
                end: bytes.len(),
                kind: TokenKind::Comment,
            });
            break;
        }
        if byte == b'"' || byte == b'`' || (byte == b'\'' && !is_rust_lifetime(language, bytes, i))
        {
            let start = i;
            i = scan_quoted(bytes, i, byte);
            tokens.push(Token {
                start,
                end: i,
                kind: TokenKind::String,
            });
            continue;
        }
        if byte.is_ascii_digit() && (i == 0 || !is_ident_continue(bytes[i - 1])) {
            let start = i;
            i = scan_number(bytes, i);
            tokens.push(Token {
                start,
                end: i,
                kind: TokenKind::Number,
            });
            continue;
        }
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = i;
            i = scan_ident(bytes, i);
            let word = &line[start..i];
            if is_keyword(language, word) {
                tokens.push(Token {
                    start,
                    end: i,
                    kind: TokenKind::Keyword,
                });
            } else if language != Language::Css
                && word.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
                && word.bytes().any(|b| b.is_ascii_lowercase())
            {
                tokens.push(Token {
                    start,
                    end: i,
                    kind: TokenKind::Type,
                });
            } else if language == Language::Css && bytes.get(i) == Some(&b':') {
                tokens.push(Token {
                    start,
                    end: i,
                    kind: TokenKind::Key,
                });
            }
            continue;
        }
        i += 1;
    }

    tokens
}

fn is_rust_lifetime(language: Language, bytes: &[u8], at: usize) -> bool {
    if language != Language::Rust {
        return false;
    }
    let next = bytes.get(at + 1).copied();
    let after = bytes.get(at + 2).copied();
    match (next, after) {
        (Some(b'\\'), _) => false,
        (Some(_), Some(b'\'')) => false,
        (Some(b), _) if b.is_ascii_alphabetic() || b == b'_' => true,
        _ => false,
    }
}

fn scan_quoted(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == quote {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

fn scan_number(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    if bytes[i] == b'-' {
        i += 1;
    }
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'_')) {
        i += 1;
    }
    i
}

fn scan_ident(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while i < bytes.len() && is_ident_continue(bytes[i]) {
        i += 1;
    }
    i
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_keyword(language: Language, word: &str) -> bool {
    match language {
        Language::Rust => matches!(
            word,
            "as" | "async"
                | "await"
                | "break"
                | "const"
                | "continue"
                | "crate"
                | "else"
                | "enum"
                | "extern"
                | "false"
                | "fn"
                | "for"
                | "if"
                | "impl"
                | "in"
                | "let"
                | "loop"
                | "match"
                | "mod"
                | "move"
                | "mut"
                | "pub"
                | "ref"
                | "return"
                | "self"
                | "Self"
                | "static"
                | "struct"
                | "super"
                | "trait"
                | "true"
                | "type"
                | "unsafe"
                | "use"
                | "where"
                | "while"
        ),
        Language::JavaScript => matches!(
            word,
            "as" | "async"
                | "await"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "default"
                | "delete"
                | "do"
                | "else"
                | "enum"
                | "export"
                | "extends"
                | "false"
                | "finally"
                | "for"
                | "from"
                | "function"
                | "if"
                | "implements"
                | "import"
                | "in"
                | "instanceof"
                | "interface"
                | "let"
                | "new"
                | "null"
                | "of"
                | "private"
                | "protected"
                | "public"
                | "readonly"
                | "return"
                | "static"
                | "super"
                | "switch"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "type"
                | "typeof"
                | "undefined"
                | "var"
                | "void"
                | "while"
                | "yield"
        ),
        Language::Python => matches!(
            word,
            "and"
                | "as"
                | "assert"
                | "async"
                | "await"
                | "break"
                | "class"
                | "continue"
                | "def"
                | "del"
                | "elif"
                | "else"
                | "except"
                | "False"
                | "finally"
                | "for"
                | "from"
                | "global"
                | "if"
                | "import"
                | "in"
                | "is"
                | "lambda"
                | "None"
                | "nonlocal"
                | "not"
                | "or"
                | "pass"
                | "raise"
                | "return"
                | "True"
                | "try"
                | "while"
                | "with"
                | "yield"
        ),
        Language::Swift => matches!(
            word,
            "actor"
                | "as"
                | "async"
                | "await"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "continue"
                | "default"
                | "defer"
                | "do"
                | "else"
                | "enum"
                | "extension"
                | "false"
                | "for"
                | "func"
                | "guard"
                | "if"
                | "import"
                | "in"
                | "init"
                | "internal"
                | "is"
                | "let"
                | "nil"
                | "private"
                | "protocol"
                | "public"
                | "return"
                | "self"
                | "Self"
                | "some"
                | "static"
                | "struct"
                | "switch"
                | "throw"
                | "throws"
                | "true"
                | "try"
                | "var"
                | "where"
                | "while"
        ),
        Language::Kotlin => matches!(
            word,
            "as" | "break"
                | "by"
                | "catch"
                | "class"
                | "companion"
                | "const"
                | "continue"
                | "data"
                | "do"
                | "else"
                | "enum"
                | "false"
                | "final"
                | "finally"
                | "for"
                | "fun"
                | "if"
                | "import"
                | "in"
                | "interface"
                | "internal"
                | "is"
                | "null"
                | "object"
                | "open"
                | "override"
                | "package"
                | "private"
                | "protected"
                | "public"
                | "return"
                | "sealed"
                | "static"
                | "super"
                | "suspend"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "val"
                | "var"
                | "void"
                | "when"
                | "while"
        ),
        Language::Go => matches!(
            word,
            "break"
                | "case"
                | "chan"
                | "const"
                | "continue"
                | "default"
                | "defer"
                | "else"
                | "fallthrough"
                | "false"
                | "for"
                | "func"
                | "go"
                | "goto"
                | "if"
                | "import"
                | "interface"
                | "map"
                | "nil"
                | "package"
                | "range"
                | "return"
                | "select"
                | "struct"
                | "switch"
                | "true"
                | "type"
                | "var"
        ),
        Language::C => matches!(
            word,
            "auto"
                | "bool"
                | "break"
                | "case"
                | "char"
                | "class"
                | "const"
                | "continue"
                | "default"
                | "do"
                | "double"
                | "else"
                | "enum"
                | "extern"
                | "false"
                | "float"
                | "for"
                | "if"
                | "inline"
                | "int"
                | "long"
                | "namespace"
                | "nullptr"
                | "private"
                | "public"
                | "return"
                | "short"
                | "signed"
                | "sizeof"
                | "static"
                | "struct"
                | "switch"
                | "template"
                | "true"
                | "typedef"
                | "typename"
                | "union"
                | "unsigned"
                | "using"
                | "virtual"
                | "void"
                | "while"
        ),
        Language::Shell => matches!(
            word,
            "case"
                | "do"
                | "done"
                | "elif"
                | "else"
                | "esac"
                | "exec"
                | "export"
                | "fi"
                | "for"
                | "function"
                | "if"
                | "in"
                | "local"
                | "readonly"
                | "return"
                | "set"
                | "then"
                | "unset"
                | "until"
                | "while"
        ),
        Language::Sql => matches!(
            word.to_ascii_uppercase().as_str(),
            "AND"
                | "AS"
                | "BY"
                | "CREATE"
                | "DELETE"
                | "DISTINCT"
                | "DROP"
                | "FROM"
                | "GROUP"
                | "HAVING"
                | "IN"
                | "INDEX"
                | "INNER"
                | "INSERT"
                | "INTO"
                | "IS"
                | "JOIN"
                | "LEFT"
                | "LIMIT"
                | "NOT"
                | "NULL"
                | "ON"
                | "OR"
                | "ORDER"
                | "PRIMARY"
                | "SELECT"
                | "SET"
                | "TABLE"
                | "UPDATE"
                | "VALUES"
                | "WHERE"
        ),
        Language::Css => matches!(
            word,
            "auto"
                | "block"
                | "flex"
                | "grid"
                | "important"
                | "inherit"
                | "inline"
                | "none"
                | "relative"
                | "absolute"
                | "sticky"
                | "var"
        ),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_markdown_inline_code_and_fenced_json() {
        let mut state = State::default();
        let line = "Send `thinks` while reasoning.";
        let tokens = highlight_line(Language::Markdown, line, &mut state);
        assert_eq!(tokens.len(), 1);
        assert_eq!(&line[tokens[0].start..tokens[0].end], "`thinks`");
        assert_eq!(tokens[0].kind, TokenKind::Code);

        let fence = "```json";
        let tokens = highlight_line(Language::Markdown, fence, &mut state);
        assert_eq!(tokens[0].kind, TokenKind::Comment);

        let json = r#"{"method": "thinking"}"#;
        let tokens = highlight_line(Language::Markdown, json, &mut state);
        assert_eq!(
            tokens
                .iter()
                .map(|t| (&json[t.start..t.end], t.kind))
                .collect::<Vec<_>>(),
            vec![
                (r#""method""#, TokenKind::Key),
                (r#""thinking""#, TokenKind::String),
            ]
        );

        let _ = highlight_line(Language::Markdown, "```", &mut state);
        assert!(state.markdown_fence.is_none());
    }

    #[test]
    fn highlights_rust_without_breaking_on_lifetimes() {
        let mut state = State::default();
        let line = r#"pub fn foo<'a>(x: &'a str) -> Option<u32> { Some(42) } // note"#;
        let tokens = highlight_line(Language::Rust, line, &mut state);
        let pairs: Vec<_> = tokens
            .iter()
            .map(|t| (&line[t.start..t.end], t.kind))
            .collect();
        assert!(pairs.contains(&("pub", TokenKind::Keyword)));
        assert!(pairs.contains(&("fn", TokenKind::Keyword)));
        assert!(pairs.contains(&("Option", TokenKind::Type)));
        assert!(pairs.contains(&("42", TokenKind::Number)));
        assert!(pairs.contains(&("// note", TokenKind::Comment)));
        assert!(!pairs.iter().any(|(_, kind)| *kind == TokenKind::String));
    }

    #[test]
    fn tokens_are_ordered_non_overlapping_and_valid_utf8() {
        let samples = [
            (
                "a.rs",
                "let s = \"héllo — 世界\"; /* block\nend */ fn x() {}",
            ),
            ("a.ts", "export const x = `template ${1}`; // café"),
            ("a.md", "Text with `côde` and **bold**"),
            ("a.json", "{\"clé\": \"valéur\", \"n\": 12.5, \"ok\": true}"),
        ];
        for (path, text) in samples {
            let lang = Language::from_path(path);
            let mut state = State::default();
            for line in text.lines() {
                let tokens = highlight_line(lang, line, &mut state);
                let mut prev = 0;
                for token in tokens {
                    assert!(
                        token.start >= prev && token.start < token.end && token.end <= line.len()
                    );
                    assert!(line.is_char_boundary(token.start) && line.is_char_boundary(token.end));
                    prev = token.end;
                }
            }
        }
    }
}
