use super::{
    out::Out,
    reach::{self, Reach},
};
use crate::{
    cli_error::{CliError, Result},
    log,
};
use meh_daemon_common::{config, formatting};
use meh_link::api::members::{Did, GetLog};
use serde_json::json;
use std::time::Duration;

const MOST: u64 = 4 * 1024 * 1024;
const LOOK: Duration = Duration::from_millis(300);

pub async fn show(follow: bool, lines: usize, out: Out) -> Result<()> {
    let home = config::home();
    let none = |_| {
        let text = format!("there's no log at {}", log::file(&home).display());
        CliError::from(text).hint("meh doctor")
    };
    let (mut reader, text) = log::Reader::open(&home, MOST).map_err(none)?;
    let mut rest = vec![];
    let all = whole_lines(&mut rest, &text);
    for line in all.iter().skip(all.len().saturating_sub(lines)) {
        print(line, out);
    }
    if !follow {
        if !rest.is_empty() {
            print(&String::from_utf8_lossy(&rest), out);
        }
        return Ok(());
    }
    loop {
        tokio::time::sleep(LOOK).await;
        for line in whole_lines(&mut rest, &reader.more()?) {
            print(&line, out);
        }
    }
}

fn whole_lines(rest: &mut Vec<u8>, more: &[u8]) -> Vec<String> {
    rest.extend_from_slice(more);
    let Some(end) = rest.iter().rposition(|byte| *byte == b'\n') else {
        return vec![];
    };
    let done: Vec<u8> = rest.drain(..=end).collect();
    let text = String::from_utf8_lossy(&done);
    text.lines().map(str::to_owned).collect()
}

fn print(line: &str, out: Out) {
    out.say(line);
    out.line(&json!({"line": line}));
}

async fn done_there(reach: &Reach, most: u32) -> Result<Vec<Did>> {
    let (mut all, mut after) = (vec![], None);
    loop {
        let limit = Some(most.saturating_sub(all.len() as u32));
        let page = reach.ask(GetLog { limit, after }).await?;
        all.extend(page.items);
        after = page.next;
        if after.is_none() || all.len() >= most as usize {
            return Ok(all);
        }
    }
}

pub async fn audit(limit: u32, out: Out) -> Result<()> {
    let reach = reach::connect().await?;
    let all = done_there(&reach, limit).await?;
    let devices = &reach.index.state.devices;
    let name = |id: &str| {
        let device = id.parse().ok().and_then(|id| devices.get(&id));
        device.map_or_else(|| id.to_owned(), |device| device.name.clone())
    };
    let newest_last = || all.iter().rev();
    let rows = newest_last().map(|it| {
        let at = formatting::format_timestamp(it.at_ms);
        vec![at, name(&it.device), it.what.clone()]
    });
    out.table(&rows.collect::<Vec<_>>());
    let data = newest_last().map(|it| {
        json!({"at_ms": it.at_ms, "id": it.device, "device": name(&it.device), "what": it.what})
    });
    out.data(&data.collect::<Vec<_>>());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_a_line_waits_for_the_rest_of_it() {
        let mut rest = vec![];
        assert_eq!(whole_lines(&mut rest, b"one\ntw"), ["one"]);
        assert_eq!(whole_lines(&mut rest, b"o"), Vec::<String>::new());
        assert_eq!(whole_lines(&mut rest, b"\nthree\n"), ["two", "three"]);
        assert!(rest.is_empty());
    }
}
