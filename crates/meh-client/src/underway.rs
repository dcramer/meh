use crate::{
    devices::{Percent, Shows},
    limits::capital,
    sidebar::Page,
};
use meh_link::api::{
    Index,
    updates::{Of, Stage},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub of: Of,
    pub page: Page,
    pub name: String,
    pub shows: Option<Shows>,
    pub why: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub shows: Option<Shows>,
    pub words: String,
    pub beside: String,
}

pub fn percent(shows: Option<Shows>) -> String {
    match shows {
        Some(Shows::Sending(percent)) => format!("{percent}%"),
        _ => String::new(),
    }
}

pub fn aloud(shows: Option<Shows>) -> String {
    match shows {
        None => "Failed".into(),
        Some(Shows::Ready) => String::new(),
        Some(Shows::Waiting) => "Next".into(),
        Some(Shows::Sending(_)) => percent(shows),
        Some(Shows::Restarting | Shows::Proving) => "Updating".into(),
        Some(Shows::Updated) => "Updated".into(),
    }
}

fn gone_through(shows: Option<Shows>) -> usize {
    match shows {
        Some(Shows::Ready | Shows::Waiting) => 0,
        Some(Shows::Sending(percent)) => usize::from(percent) / 2,
        Some(Shows::Restarting | Shows::Proving) => 50,
        Some(Shows::Updated) | None => 100,
    }
}

pub fn line(rows: &[Row], app: Option<Shows>) -> Option<Line> {
    let rows = rows.iter().map(|row| (&*row.name, row.shows));
    let app_too = app.filter(|shows| *shows != Shows::Ready);
    let all: Vec<_> = rows
        .chain(app_too.map(|shows| ("this app", Some(shows))))
        .collect();
    let failed: Vec<_> = all.iter().filter(|(_, shows)| shows.is_none()).collect();
    let done = all
        .iter()
        .filter(|(_, shows)| *shows == Some(Shows::Updated));
    let done = done.count();
    let goes_on = failed.len() + done < all.len();
    let (shows, words, beside) = match (&*all, &*failed) {
        ([], _) => (app, "Restart to update".into(), String::new()),
        ([(name, shows)], []) if goes_on => (*shows, format!("Updating {name}"), percent(*shows)),
        _ if goes_on => {
            let gone: usize = all.iter().map(|(_, shows)| gone_through(*shows)).sum();
            let percent = Percent::try_from(gone / all.len()).unwrap_or(100);
            let count = format!("{done} of {}", all.len());
            (Some(Shows::Sending(percent)), "Updating".into(), count)
        }
        (_, []) => (Some(Shows::Updated), "Updated".into(), String::new()),
        (_, [(name, _)]) => (None, format!("{name} didn't update"), String::new()),
        (_, several) => (
            None,
            format!("{} updates failed", several.len()),
            String::new(),
        ),
    };
    (!all.is_empty() || app.is_some()).then_some(Line {
        shows,
        words,
        beside,
    })
}

pub fn has_updated(index: &Index, of: &Of) -> bool {
    let mut rows = index.underway.iter();
    rows.any(|row| row.of == *of && row.is == Stage::Done)
}

pub fn rows(index: &Index, extension: impl Fn(&str) -> String) -> Vec<Row> {
    let rows = index.underway.iter().filter_map(|row| {
        let (page, name) = match &row.of {
            Of::Device { device } => (Page::Devices, index.state.device_name(*device)),
            Of::Agent { agent } => (Page::Profiles, agent.clone()),
            Of::Extension { extension: id } => (Page::Extensions, extension(id)),
            Of::Skills { repository } => {
                let known = index.skills.get(repository).map(|its| its.name.clone());
                let name = known.filter(|name| !name.is_empty());
                (Page::Skills, name.unwrap_or_else(|| repository.clone()))
            }
            Of::Unknown => return None,
        };
        let shows = match &row.is {
            Stage::Waits => Some(Shows::Waiting),
            Stage::Going {
                percent: Some(percent),
            } => Some(Shows::Sending(*percent)),
            Stage::Going { percent: None } => Some(Shows::Restarting),
            Stage::Checking => Some(Shows::Proving),
            Stage::Done => Some(Shows::Updated),
            Stage::Failed { .. } => None,
            Stage::Unknown => return None,
        };
        let why = match &row.is {
            Stage::Failed { why } if !why.is_empty() => {
                Some(format!("{}.", capital(why.trim_end_matches('.'))))
            }
            _ => None,
        };
        Some(Row {
            of: row.of.clone(),
            page,
            name,
            shows,
            why,
        })
    });
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{KnownSkills, updates::Underway},
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::Device,
    };
    use meh_proto::id::DeviceId;

    #[test]
    fn each_row_says_a_name_and_what_its_mark_cant_and_a_newer_gateways_are_left_out() {
        let device = DeviceId::made_at(1);
        let of_skills = Of::Skills {
            repository: "github.com/acme/skills".into(),
        };
        let codex = || Of::Agent {
            agent: "Codex".into(),
        };
        let toy = Of::Extension {
            extension: "own:toy".into(),
        };
        let why = "the disk is full".to_owned();
        let going = |percent| Stage::Going { percent };
        let underway = [
            (Of::Device { device }, going(Some(40))),
            (codex(), going(None)),
            (toy.clone(), Stage::Done),
            (of_skills, Stage::Waits),
            (Of::Device { device }, Stage::Failed { why }),
            (codex(), Stage::Checking),
            (codex(), Stage::Unknown),
            (Of::Unknown, Stage::Done),
        ];
        let mut index = Index {
            underway: underway.map(|(of, is)| Underway { of, is }).into(),
            ..Index::default()
        };
        let key = DeviceKey::generate().public();
        let forge = Device::new("forge".into(), DeviceKind::Computer, key);
        index.state.devices.insert(device, forge);
        let skills = KnownSkills {
            name: "acme/skills".into(),
            ..KnownSkills::default()
        };
        index.skills.insert("github.com/acme/skills".into(), skills);
        let rows = rows(&index, |id| format!("The {id}"));
        let said: Vec<_> = rows
            .iter()
            .map(|row| (row.page, &*row.name, percent(row.shows), aloud(row.shows)))
            .collect();
        let row = |page, name, beside: &str, says: &str| (page, name, beside.into(), says.into());
        assert_eq!(
            said,
            [
                row(Page::Devices, "forge", "40%", "40%"),
                row(Page::Profiles, "Codex", "", "Updating"),
                row(Page::Extensions, "The own:toy", "", "Updated"),
                row(Page::Skills, "acme/skills", "", "Next"),
                row(Page::Devices, "forge", "", "Failed"),
                row(Page::Profiles, "Codex", "", "Updating"),
            ]
        );
        assert_eq!(rows[4].why.as_deref(), Some("The disk is full."));
        assert!(has_updated(&index, &toy) && !has_updated(&index, &codex()));
    }

    fn row(name: &str, shows: Option<Shows>) -> Row {
        Row {
            of: Of::Unknown,
            page: Page::Devices,
            name: name.into(),
            shows,
            why: None,
        }
    }

    fn says(rows: &[Row], app: Option<Shows>) -> (Option<Shows>, String) {
        let line = line(rows, app).unwrap();
        let says = format!("{} {}", line.words, line.beside);
        (line.shows, says.trim_end().to_owned())
    }

    #[test]
    fn one_line_says_how_all_of_it_goes() {
        let done = || row("maximus", Some(Shows::Updated));
        let sent = || row("forge", Some(Shows::Sending(40)));
        let checks = || row("atlas", Some(Shows::Proving));
        let sending = |percent| Some(Shows::Sending(percent));
        assert_eq!(line(&[], None), None);
        assert_eq!(
            says(&[sent()], None),
            (sending(40), "Updating forge 40%".into())
        );
        assert_eq!(
            says(&[done(), sent(), checks()], None),
            (sending(56), "Updating 1 of 3".into())
        );
        assert_eq!(
            says(&[done(), done()], None),
            (Some(Shows::Updated), "Updated".into())
        );
    }

    #[test]
    fn a_failure_is_said_once_nothing_goes_on() {
        let failed = || row("forge", None);
        let done = || row("maximus", Some(Shows::Updated));
        let waits = || row("atlas", Some(Shows::Waiting));
        assert_eq!(
            says(&[failed(), done(), waits()], None).1,
            "Updating 1 of 3"
        );
        assert_eq!(
            says(&[failed(), done()], None),
            (None, "forge didn't update".into())
        );
        assert_eq!(says(&[failed(), failed()], None).1, "2 updates failed");
    }

    #[test]
    fn it_offers_the_restart_only_when_thats_all_there_is() {
        let ready = Some(Shows::Ready);
        let done = || row("maximus", Some(Shows::Updated));
        let sent = || row("forge", Some(Shows::Sending(40)));
        assert_eq!(says(&[], ready), (ready, "Restart to update".into()));
        assert_eq!(says(&[done()], ready).1, "Updated");
        assert_eq!(says(&[sent()], ready).1, "Updating forge 40%");
        assert_eq!(says(&[], Some(Shows::Restarting)).1, "Updating this app");
        assert_eq!(
            says(&[sent()], Some(Shows::Restarting)).1,
            "Updating 0 of 2"
        );
    }
}
