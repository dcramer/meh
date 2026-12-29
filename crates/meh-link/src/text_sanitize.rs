use regex::Regex;
use std::sync::LazyLock;

const A_TAB: &str = "    ";

static ODD_SPACES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\r\p{Zs}\u{2800}]").expect("it's written right"));
static UNSEEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\p{C}\p{Zl}\p{Zp}\p{Default_Ignorable_Code_Point}]").expect("it's written right")
});

pub fn has_unseen(text: &str) -> bool {
    UNSEEN.is_match(text)
}

pub fn line(text: &str) -> String {
    let text = text.replace('\t', A_TAB);
    let text = ODD_SPACES.replace_all(&text, " ");
    let text = UNSEEN.replace_all(&text, "");
    text.trim_end().to_owned()
}

pub fn lines(text: &str) -> String {
    let lines: Vec<_> = text.split('\n').map(line).collect();
    lines.join("\n")
}

pub fn on_one_line(text: &str) -> String {
    let text = lines(text);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_can_be_seen_is_left_and_the_lines_keep_their_shape() {
        let said =
            "\u{7}Error:\u{202e} no\u{200b}pe\r\n\tat main\u{a0}(a.js:1) \n\nn\u{fe0f}o\u{2028}de";
        assert_eq!(lines(said), "Error: nope\n    at main (a.js:1)\n\nnode");
        assert_eq!(on_one_line(said), "Error: nope at main (a.js:1) node");
        assert_eq!(line("één ツール ✓"), "één ツール ✓");
    }
}
