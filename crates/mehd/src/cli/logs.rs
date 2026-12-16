use super::{out::Out, reach};
use crate::{
    config,
    problem::{Problem, Result},
    service, words,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    time::Duration,
};

const MOST: u64 = 4 * 1024 * 1024;
const LOOK: Duration = Duration::from_millis(300);

pub async fn show(follow: bool, lines: usize, out: Out) -> Result<()> {
    let path = service::log_file(&config::home());
    let none = |_| {
        let text = format!("there's no log at {}", path.display());
        Problem::from(text).hint("meh doctor")
    };
    let mut file = File::open(&path).map_err(none)?;
    let end = file.metadata()?.len();
    file.seek(SeekFrom::Start(end.saturating_sub(MOST)))?;
    let mut text = vec![];
    file.read_to_end(&mut text)?;
    let mut at = file.stream_position()?;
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
        let Ok(mut file) = File::open(&path) else {
            continue;
        };
        if file.metadata()?.len() < at {
            (at, rest) = (0, vec![]);
        }
        file.seek(SeekFrom::Start(at))?;
        let mut more = vec![];
        at += file.read_to_end(&mut more)? as u64;
        for line in whole_lines(&mut rest, &more) {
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

pub async fn audit(limit: u32, out: Out) -> Result<()> {
    #[derive(Deserialize)]
    struct Audited {
        at_ms: u64,
        device: String,
        what: String,
    }
    let reach = reach::connect().await?;
    let all: Vec<Audited> = reach.get(&format!("/v1/audit?limit={limit}")).await?;
    let devices = &reach.index.state.devices;
    let name = |id: &str| {
        let device = id.parse().ok().and_then(|id| devices.get(&id));
        device.map_or_else(|| id.to_owned(), |device| device.name.clone())
    };
    let newest_last = || all.iter().rev();
    let rows = newest_last().map(|it| {
        let at = words::stamp(it.at_ms);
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
