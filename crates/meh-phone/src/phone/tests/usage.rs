use super::*;

#[test]
fn usage_is_followed_until_neither_its_page_nor_the_sheet_shows_it() {
    let mut bench = bench();
    let mut shows = |by, on| {
        bench.ask(json!({"ask": "usage", "by": by, "on": on}));
        let actor = &bench.actor;
        let news = actor.usage.news(&actor.board.index, true, now_ms());
        news.is_some()
    };
    assert!(shows("page", true));
    assert!(shows("sheet", true));
    assert!(shows("sheet", false), "the page is still there");
    assert!(!shows("page", false));
}
