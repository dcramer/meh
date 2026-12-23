use meh_proto::content::Block;

const STARTS: &str = "<meh-note>\n";
const ENDS: &str = "\n</meh-note>";

pub fn note(text: &str) -> Block {
    Block::text(format!("{STARTS}{text}{ENDS}"))
}

pub fn noted(block: &Block) -> Option<&str> {
    match block {
        Block::Text { text } => text.strip_prefix(STARTS)?.strip_suffix(ENDS),
        _ => None,
    }
}
