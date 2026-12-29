use super::budget::Budget;
use std::{iter::Peekable, str::Chars};

const UNKNOWN: char = '\0';

const MAY_RUN_AGAIN_OR_NOT: [&str; 7] = ["if", "elif", "while", "until", "for", "select", "coproc"];

const GOES_ON: [&str; 13] = [
    "!", "{", "}", "if", "then", "elif", "else", "fi", "while", "until", "do", "done", "coproc",
];

#[derive(Debug, Default)]
pub(super) struct Command {
    pub(super) words: Vec<String>,
    pub(super) inside: Vec<String>,
}

#[derive(Debug, PartialEq)]
enum Token {
    Word(String),
    Pipe,
    Next,
    Opens,
    End,
}

struct Document {
    ends_with: String,
    is_indented: bool,
}

struct Reader<'a> {
    budget: &'a mut Budget,
    left: Peekable<Chars<'a>>,
    inside: Vec<String>,
    documents: Vec<Document>,
}

pub(super) fn read(script: &str, budget: &mut Budget) -> Option<Vec<Vec<Command>>> {
    budget.reads(script)?;
    let mut reader = Reader {
        budget,
        left: script.chars().peekable(),
        inside: vec![],
        documents: vec![],
    };
    let mut pipes = vec![vec![]];
    let mut command = Command::default();
    let (mut is_a_condition, mut is_a_list) = (false, false);
    loop {
        let token = reader.next()?;
        command.inside.append(&mut reader.inside);
        if let Token::Word(word) = &token
            && command.words.is_empty()
            && !is_a_condition
            && !is_a_list
            && MAY_RUN_AGAIN_OR_NOT.contains(&word.as_str())
        {
            reader.budget.misses();
        }
        match token {
            Token::Word(word) if is_a_condition => is_a_condition = word != "]]",
            Token::Pipe | Token::Next | Token::Opens if is_a_condition => {}
            Token::Word(_) if is_a_list => {}
            Token::Word(word) if !command.words.is_empty() => command.words.push(word),
            Token::Word(word) => match word.as_str() {
                "case" | "function" => {
                    reader.budget.misses();
                    break;
                }
                "for" | "select" => is_a_list = true,
                word if GOES_ON.contains(&word) => {}
                _ => {
                    is_a_condition = word == "[[";
                    command.words.push(word);
                }
            },
            Token::Opens if command.words.is_empty() => {}
            Token::Opens => return None,
            Token::Pipe | Token::Next | Token::End => {
                let done = std::mem::take(&mut command);
                if !done.words.is_empty() || !done.inside.is_empty() {
                    pipes.last_mut()?.push(done);
                }
                is_a_list = false;
                match token {
                    Token::Pipe => {}
                    Token::End => break,
                    _ => pipes.push(vec![]),
                }
            }
        }
    }
    pipes.retain(|pipe| !pipe.is_empty());
    Some(pipes)
}

impl Reader<'_> {
    fn takes(&mut self, wanted: char) -> bool {
        self.left.next_if_eq(&wanted).is_some()
    }

    fn next(&mut self) -> Option<Token> {
        loop {
            let Some(next) = self.left.peek().copied() else {
                return Some(Token::End);
            };
            match next {
                ' ' | '\t' | '\r' => {
                    self.left.next();
                }
                '#' => while self.left.next_if(|c| *c != '\n').is_some() {},
                '\n' => {
                    self.left.next();
                    self.passes_documents(None);
                    return Some(Token::Next);
                }
                ';' => {
                    self.left.next();
                    return Some(Token::Next);
                }
                '|' => {
                    self.left.next();
                    let is_or = self.takes('|');
                    self.takes('&');
                    return Some(if is_or { Token::Next } else { Token::Pipe });
                }
                '&' => {
                    self.left.next();
                    if self.left.peek() != Some(&'>') {
                        if !self.takes('&') {
                            self.budget.misses();
                        }
                        return Some(Token::Next);
                    }
                }
                '(' => {
                    self.left.next();
                    let is_a_sum = self.takes('(');
                    return (!is_a_sum).then_some(Token::Opens);
                }
                ')' => {
                    self.left.next();
                    return Some(Token::Next);
                }
                '<' | '>' => self.redirects()?,
                _ => {
                    let word = self.word()?;
                    let is_a_number = word.bytes().all(|b| b.is_ascii_digit());
                    let redirects = matches!(self.left.peek(), Some('<' | '>'));
                    self.budget.has_a_word()?;
                    if !(is_a_number && redirects && !word.is_empty()) {
                        return Some(Token::Word(word));
                    }
                }
            }
        }
    }

    fn redirects(&mut self) -> Option<()> {
        let is_input = self.left.next()? == '<';
        if self.takes('(') {
            let script = self.nested()?;
            self.inside.push(script);
            return Some(());
        }
        if is_input && self.takes('<') && !self.takes('<') {
            let document = self.document(None)?;
            self.documents.push(document);
            return Some(());
        }
        while self.left.next_if(|c| ">&|".contains(*c)).is_some() {}
        while self.left.next_if(|c| " \t".contains(*c)).is_some() {}
        self.word().map(drop)
    }

    fn document(&mut self, mut copy: Option<&mut String>) -> Option<Document> {
        let is_indented = self.takes('-');
        while self.left.next_if(|c| " \t".contains(*c)).is_some() {}
        let ends_with = self.word()?;
        if let Some(copy) = &mut copy {
            copy.push_str(if is_indented { "-'" } else { "'" });
            copy.push_str(&ends_with);
            copy.push('\'');
        }
        Some(Document {
            ends_with,
            is_indented,
        })
    }

    fn passes_documents(&mut self, mut copy: Option<&mut String>) {
        for document in std::mem::take(&mut self.documents) {
            while self.left.peek().is_some() {
                let mut line = String::new();
                while let Some(c) = self.left.next_if(|c| *c != '\n') {
                    line.push(c);
                }
                self.left.next();
                if let Some(copy) = &mut copy {
                    copy.push_str(&line);
                    copy.push('\n');
                }
                let line = match document.is_indented {
                    true => line.trim_start_matches('\t'),
                    false => &line,
                };
                if line.trim_end_matches('\r') == document.ends_with {
                    break;
                }
            }
        }
    }

    fn word(&mut self) -> Option<String> {
        let mut word = String::new();
        while let Some(c) = self.left.next_if(|c| !" \t\r\n;&|()<>".contains(*c)) {
            match c {
                '\'' => self.quoted(&mut word)?,
                '"' => self.in_quotes(&mut word)?,
                '\\' => word.extend(self.left.next().filter(|c| *c != '\n')),
                '$' => self.expands(&mut word)?,
                '`' => self.in_backticks(&mut word)?,
                c => word.push(c),
            }
        }
        Some(word)
    }

    fn quoted(&mut self, word: &mut String) -> Option<()> {
        loop {
            match self.left.next()? {
                '\'' => return Some(()),
                c => word.push(c),
            }
        }
    }

    fn in_quotes(&mut self, word: &mut String) -> Option<()> {
        loop {
            match self.left.next()? {
                '"' => return Some(()),
                '\\' => match self.left.next()? {
                    '\n' => {}
                    c if "\"\\$`".contains(c) => word.push(c),
                    c => word.extend(['\\', c]),
                },
                '$' => self.expands(word)?,
                '`' => self.in_backticks(word)?,
                c => word.push(c),
            }
        }
    }

    fn in_backticks(&mut self, word: &mut String) -> Option<()> {
        let mut script = String::new();
        loop {
            match self.left.next()? {
                '`' => break,
                '\\' => script.push(self.left.next()?),
                c => script.push(c),
            }
        }
        self.inside.push(script);
        word.push(UNKNOWN);
        Some(())
    }

    fn expands(&mut self, word: &mut String) -> Option<()> {
        match self.left.peek() {
            Some('(') => {
                self.left.next();
                let is_a_sum = self.left.peek() == Some(&'(');
                let script = self.nested()?;
                if !is_a_sum {
                    self.inside.push(script);
                }
            }
            Some('{') => while self.left.next()? != '}' {},
            Some('\'') => {
                self.left.next();
                loop {
                    match self.left.next()? {
                        '\'' => return Some(()),
                        '\\' => word.extend(['\\', self.left.next()?]),
                        c => word.push(c),
                    }
                }
            }
            Some(c) if c.is_ascii_alphanumeric() || *c == '_' => {
                let is_a_name = |c: &char| c.is_ascii_alphanumeric() || *c == '_';
                while self.left.next_if(is_a_name).is_some() {}
            }
            Some(c) if "?$!#@*-".contains(*c) => {
                self.left.next();
            }
            _ => {
                word.push('$');
                return Some(());
            }
        }
        word.push(UNKNOWN);
        Some(())
    }

    fn nested(&mut self) -> Option<String> {
        self.budget.enters()?;
        let script = self.balanced();
        self.budget.leaves();
        script
    }

    fn balanced(&mut self) -> Option<String> {
        let before = std::mem::take(&mut self.documents);
        let mut script = String::new();
        let mut depth = 1;
        while depth > 0 {
            let c = self.left.next()?;
            script.push(c);
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                '\\' => script.push(self.left.next()?),
                '\'' => self.copies_until('\'', &mut script)?,
                '"' => self.copies_until('"', &mut script)?,
                '\n' => self.passes_documents(Some(&mut script)),
                '<' if self.takes('<') => {
                    script.push('<');
                    if self.takes('<') {
                        script.push('<');
                        continue;
                    }
                    let document = self.document(Some(&mut script))?;
                    self.documents.push(document);
                }
                _ => {}
            }
        }
        script.pop();
        self.documents = before;
        Some(script)
    }

    fn copies_until(&mut self, quote: char, script: &mut String) -> Option<()> {
        loop {
            let c = self.left.next()?;
            script.push(c);
            match c {
                c if c == quote => return Some(()),
                '\\' if quote == '"' => script.push(self.left.next()?),
                '$' if quote == '"' && self.takes('(') => {
                    script.push('(');
                    script.push_str(&self.nested()?);
                    script.push(')');
                }
                _ => {}
            }
        }
    }
}
