use std::ffi::OsString;

pub fn modern(args: Vec<OsString>) -> Vec<OsString> {
    let is_option = |arg: &OsString| arg.to_string_lossy().starts_with('-');
    let Some(at) = args.iter().skip(1).position(|arg| !is_option(arg)) else {
        return args;
    };
    let at = at + 1;
    let first_word_may_be_an_options_value = args[1..at].iter().any(|arg| arg != "--json");
    if first_word_may_be_an_options_value {
        return args;
    }
    let (before, rest) = args.split_at(at);
    let word = |index: usize| rest.get(index).and_then(|word| word.to_str());
    let new: Vec<OsString> = match (word(0), word(1)) {
        (Some("gateway" | "join" | "code" | "reset" | "uninstall"), _) => put(&["setup"], rest),
        (Some("computers"), _) => put(&["computer", "list"], &rest[1..]),
        (Some("wait"), _) => wait(&rest[1..]),
        _ => rest.to_vec(),
    };
    [before, &new].concat()
}

fn wait(rest: &[OsString]) -> Vec<OsString> {
    let is_minutes = |arg: &OsString| arg == "--minutes";
    let at = rest.iter().position(is_minutes).unwrap_or(rest.len());
    let (before, minutes) = rest.split_at(at);
    let (minutes, after) = minutes.split_at(minutes.len().min(2));
    let others = [before, after].concat();
    let what = others.first().and_then(|what| what.to_str());
    let new = match what {
        Some("threads") => {
            let is_thread = |arg: &&OsString| !arg.to_string_lossy().starts_with('-');
            let count = others[1..].iter().take_while(is_thread).count();
            let (threads, options) = others[1..].split_at(count);
            let named = |thread: &OsString| [OsString::from("--thread"), thread.clone()];
            let named: Vec<_> = threads.iter().flat_map(named).collect();
            put(&["wait"], &[&named, options].concat())
        }
        Some(what @ ("checks" | "review" | "time")) => put(&["wait", "--for", what], &others[1..]),
        _ => return put(&["wait"], rest),
    };
    [&new, minutes].concat()
}

fn put(first: &[&str], rest: &[OsString]) -> Vec<OsString> {
    let first = first.iter().map(OsString::from);
    first.chain(rest.iter().cloned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_from_before_still_mean_the_same() {
        for (old, new) in [
            (
                "mehd gateway --code K7Q4M2",
                "mehd setup gateway --code K7Q4M2",
            ),
            (
                "meh join atlas --code K7Q4M2",
                "meh setup join atlas --code K7Q4M2",
            ),
            ("mehd code", "mehd setup code"),
            ("meh reset --yes", "meh setup reset --yes"),
            ("meh uninstall", "meh setup uninstall"),
            ("meh computers --tag gpu", "meh computer list --tag gpu"),
            ("meh wait threads a b", "meh wait --thread a --thread b"),
            (
                "meh wait threads a b --minutes 5",
                "meh wait --thread a --thread b --minutes 5",
            ),
            (
                "meh wait checks --minutes 5",
                "meh wait --for checks --minutes 5",
            ),
            ("meh wait time", "meh wait --for time"),
            (
                "meh wait --minutes 5 checks",
                "meh wait --for checks --minutes 5",
            ),
            (
                "meh wait --minutes 5 --thread a",
                "meh wait --minutes 5 --thread a",
            ),
            ("meh --json code", "meh --json setup code"),
            ("meh doctor --report", "meh doctor --report"),
            ("meh wait --thread a", "meh wait --thread a"),
            (
                "mehd --join code --code K7Q4M2",
                "mehd --join code --code K7Q4M2",
            ),
            ("mehd --gateway", "mehd --gateway"),
            ("mehd", "mehd"),
        ] {
            let words = |line: &str| line.split(' ').map(OsString::from).collect::<Vec<_>>();
            assert_eq!(modern(words(old)), words(new), "{old}");
        }
    }
}
