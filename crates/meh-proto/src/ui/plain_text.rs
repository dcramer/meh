use super::{
    Around, Button, ChartMarker, ChartSeries, ChartUnit, CheckRow, Gate, GraphBox, Icon, PrGroup,
    PullRequestView, Row, Said, Standing, Stat, Tone, View,
};
use crate::event::PullRequest;

const DEEPEST: u32 = 20;

impl View {
    pub fn to_plain_text(&self) -> String {
        match self {
            Self::Column { children } => lines(children.iter().map(Self::to_plain_text)),
            Self::Heading { text } => format!("\n## {text}"),
            Self::Text { text } | Self::Quiet { text } | Self::Markdown { text } => text.clone(),
            Self::Status {
                label,
                tone: its_tone,
                detail,
            } => {
                let about = [
                    its_tone.map(tone).unwrap_or_default().to_owned(),
                    detail.clone().unwrap_or_default(),
                ];
                beside(label, &about)
            }
            Self::Notice {
                text,
                tone: its_tone,
                title,
            } => {
                let head = title.as_deref().unwrap_or_default();
                let tone_str = its_tone.map(tone).filter(|t| !t.is_empty());
                if head.is_empty() {
                    if text.is_empty() {
                        return String::new();
                    }
                    return match tone_str {
                        Some(t) => format!("({t}) {text}"),
                        None => text.clone(),
                    };
                }
                let first = match tone_str {
                    Some(t) => format!("{head} ({t})"),
                    None => head.to_owned(),
                };
                lines([first, text.clone()])
            }
            Self::CopyField {
                value, label, open, ..
            } => {
                let mut parts = Vec::new();
                if let Some(label) = label.as_deref().filter(|s| !s.is_empty()) {
                    if value.is_empty() {
                        parts.push(label.to_owned());
                    } else {
                        parts.push(format!("{label}: {value}"));
                    }
                } else if !value.is_empty() {
                    parts.push(value.clone());
                }
                if !value.is_empty() {
                    parts.push("[Copy]".to_owned());
                }
                if open.as_deref().is_some_and(|u| !u.is_empty()) {
                    parts.push("[Open]".to_owned());
                }
                parts.join(" ")
            }
            Self::Facts { rows, .. } => {
                lines(rows.iter().map(|(name, value)| format!("{name}: {value}")))
            }
            Self::Rows { rows, total_ms, .. } => lines(rows.iter().map(|its| row(its, *total_ms))),
            Self::Graph { boxes } => lines(boxes.iter().map(|it| in_a_graph(it, boxes))),
            Self::Diff { path, text } => format!("{path}\n{text}"),
            Self::File { path } => path.clone(),
            Self::Code {
                path, text, line, ..
            } => match line {
                Some(line) => format!("{path}, at line {line}\n{text}"),
                None => format!("{path}\n{text}"),
            },
            Self::Buttons { buttons } => all_buttons(buttons),
            Self::Input {
                placeholder,
                button,
                ..
            } => format!("[{placeholder}] [{button}]"),
            Self::Pick {
                label,
                choices,
                chosen,
                none,
                detail,
                ..
            } => {
                let its = choices.iter().find(|it| Some(&it.value) == chosen.as_ref());
                let its = its.map(|it| it.label.as_str()).or(none.as_deref());
                let all: Vec<_> = choices.iter().map(|it| it.label.as_str()).collect();
                let picked = format!(
                    "{label}: {} (of {})",
                    its.unwrap_or("nothing chosen"),
                    all.join(", ")
                );
                lines([picked, detail.clone().unwrap_or_default()])
            }
            Self::Bars {
                label,
                values,
                first,
                last,
            } => {
                let values: Vec<_> = values.iter().map(ToString::to_string).collect();
                format!("{label}, {first} to {last}: {}", values.join(", "))
            }
            Self::Meter { label, percent } => format!("{label}: {percent:.0}%"),
            Self::Shares { shares } => {
                lines(shares.iter().map(|it| format!("{}: {}", it.label, it.says)))
            }
            Self::Stats { stats } => lines(stats.iter().map(stat)),
            Self::Chart {
                label,
                labels,
                series,
                markers,
                unit,
            } => chart(label, labels, series, markers, *unit),
            Self::Table { head, rows } => {
                let all = [head].into_iter().chain(rows);
                lines(all.map(|cells| cells.join(" | ")))
            }
            Self::PullRequest(view) => pull_request(view),
            Self::PullRequests { groups } => lines(groups.iter().map(prs)),
            Self::Terminal { .. } => "A terminal".to_owned(),
            Self::Page { url } => match url {
                Some(url) => format!("A web page at {url}"),
                None => "No page is open".to_owned(),
            },
            Self::Nothing {
                title,
                text,
                button,
            } => {
                let button = button.as_ref().map(in_brackets).unwrap_or_default();
                lines([title.clone(), text.clone(), button])
            }
            Self::Html(its) => its.text.clone(),
            Self::Unknown => "Unsupported content in this version of meh".to_owned(),
        }
    }
}

impl Around {
    pub fn to_plain_text(&self) -> String {
        let steps = self.trail.iter().map(|step| step.label.as_str());
        let search = self.search.as_ref().map(|its| match its.typed.is_empty() {
            true => format!("[{}]", its.label),
            false => format!("[{}: {}]", its.label, its.typed),
        });
        let trail = steps.collect::<Vec<_>>().join(" > ");
        lines([trail, search.unwrap_or_default()])
    }
}

fn lines(all: impl IntoIterator<Item = String>) -> String {
    let all: Vec<_> = all.into_iter().filter(|it| !it.is_empty()).collect();
    all.join("\n")
}

fn prs(group: &PrGroup) -> String {
    let rows = group.rows.iter().map(|row| {
        let PullRequest {
            number,
            title,
            status,
            url,
            ..
        } = &row.is;
        format!("- #{number} {title}: {}, {url}", status.words())
    });
    let head = format!("\n## {}", group.name);
    lines([head].into_iter().chain(rows))
}

fn beside(first: &str, more: &[String]) -> String {
    let more: Vec<_> = more.iter().filter(|it| !it.is_empty()).cloned().collect();
    match more.is_empty() {
        true => first.to_owned(),
        false => format!("{first} ({})", more.join(", ")),
    }
}

fn indented(text: &str, by: usize) -> String {
    let all = text.lines().map(|line| format!("{}{line}", " ".repeat(by)));
    lines(all)
}

fn in_brackets(button: &Button) -> String {
    format!("[{}]", button.label)
}

fn all_buttons(buttons: &[Button]) -> String {
    let all: Vec<_> = buttons.iter().map(in_brackets).collect();
    all.join(" ")
}

fn icon(icon: Icon) -> &'static str {
    match icon {
        Icon::Folder => "folder",
        Icon::Passed => "passed",
        Icon::Failed => "failed",
        Icon::Running => "running",
        Icon::Skipped => "skipped",
        Icon::File | Icon::Person | Icon::Project | Icon::Unknown => "",
    }
}

fn tone(tone: Tone) -> &'static str {
    match tone {
        Tone::Good => "good",
        Tone::Warn => "warn",
        Tone::Bad => "bad",
        Tone::Unknown => "",
    }
}

fn stat(stat: &Stat) -> String {
    let about = [
        stat.detail.clone(),
        stat.tone.map(tone).unwrap_or_default().to_owned(),
    ];
    beside(&format!("{}: {}", stat.label, stat.value), &about)
}

fn chart_value(value: Option<f64>, unit: Option<ChartUnit>) -> String {
    let Some(value) = value else {
        return "-".to_owned();
    };
    match unit {
        Some(ChartUnit::Ms) => format!("{value} ms"),
        Some(ChartUnit::Percent) => format!("{value}%"),
        Some(ChartUnit::Usd) => format!("${value}"),
        Some(ChartUnit::Count | ChartUnit::Unknown) | None => value.to_string(),
    }
}

fn chart(
    label: &str,
    labels: &[String],
    series: &[ChartSeries],
    markers: &[ChartMarker],
    unit: Option<ChartUnit>,
) -> String {
    let range = match (labels.first(), labels.last()) {
        (Some(first), Some(last)) => format!("{first} to {last}"),
        _ => String::new(),
    };
    let head = match (label.is_empty(), range.is_empty()) {
        (false, false) => format!("{label} ({range})"),
        (false, true) => label.to_owned(),
        (true, false) => range,
        (true, true) => String::new(),
    };
    let series_lines = series.iter().map(|its| {
        let values: Vec<_> = its
            .values
            .iter()
            .map(|value| chart_value(*value, unit))
            .collect();
        let name = beside(
            &its.label,
            &[its.tone.map(tone).unwrap_or_default().to_owned()],
        );
        format!("- {name}: {}", values.join(", "))
    });
    let marker_lines = markers.iter().map(|marker| {
        let at = labels.get(marker.at).map(String::as_str).unwrap_or("");
        let about = [at.to_owned(), marker.detail.clone()];
        format!("- {}", beside(&marker.label, &about))
    });
    lines(
        std::iter::once(head)
            .chain(series_lines)
            .chain(marker_lines),
    )
}

fn row(row: &Row, total_ms: Option<f64>) -> String {
    let counts = row.counts.map(|(more, less)| format!("+{more} -{less}"));
    let timing = row.timing.as_ref().map(|its| match total_ms {
        Some(total) => format!(
            "{} ms at +{} ms of {} ms",
            its.duration_ms, its.start_ms, total
        ),
        None => format!("{} ms at +{} ms", its.duration_ms, its.start_ms),
    });
    let thread = row.thread.as_ref().map(|id| format!("thread {id}"));
    let about = [
        row.icon.map(icon).unwrap_or_default().to_owned(),
        row.tone.map(tone).unwrap_or_default().to_owned(),
        row.detail.clone(),
        row.says.clone(),
        counts.unwrap_or_default(),
        timing.unwrap_or_default(),
        thread.unwrap_or_default(),
    ];
    let first = format!("- {}", beside(&row.title, &about));
    let more = [
        first,
        indented(row.body.as_deref().unwrap_or_default(), 2),
        indented(&all_buttons(&row.buttons), 2),
    ];
    indented(&lines(more), row.indent.min(DEEPEST) as usize * 2)
}

fn in_a_graph(it: &GraphBox, all: &[GraphBox]) -> String {
    let above = it.below.as_ref().map(|below| {
        let its = all.iter().find(|its| its.id().as_ref() == Some(below));
        let title = its.map(|its| its.title.as_str());
        format!(
            "below {}",
            title.filter(|its| !its.is_empty()).unwrap_or(below)
        )
    });
    let thread = it.thread.map(|id| format!("thread {id}"));
    let (title, thread) = match it.title.is_empty() {
        true => (thread.unwrap_or_default(), None),
        false => (it.title.clone(), thread),
    };
    let about = [
        it.detail.clone(),
        above.unwrap_or_default(),
        thread.unwrap_or_default(),
    ];
    format!("- {}", beside(&title, &about))
}

fn stands(standing: Standing) -> String {
    let word = match standing {
        Standing::Passed => "passed",
        Standing::Failed => "failed",
        Standing::Running => "running",
        Standing::Waits => "waits",
        Standing::Nothing => "",
    };
    word.to_owned()
}

fn check(check: &CheckRow) -> String {
    let about = [stands(check.stands), check.url.clone().unwrap_or_default()];
    format!("  - {}", beside(&check.name, &about))
}

fn gate(gate: &Gate) -> String {
    let first = beside(&gate.name, &[stands(gate.stands), gate.says.clone()]);
    let checks = gate.first.iter().chain(&gate.rest).map(check);
    lines([format!("- {first}")].into_iter().chain(checks))
}

fn said(said: &Said) -> String {
    let who = beside(&said.author, std::slice::from_ref(&said.about));
    lines([format!("{who}:"), indented(&said.body, 2)])
}

fn pull_request(view: &PullRequestView) -> String {
    let title = format!("#{} {}", view.is.number, view.title);
    let about = [
        title,
        view.is.url.clone(),
        view.trouble.clone().unwrap_or_default(),
    ];
    let gates = view.gates.iter().map(gate);
    let more = [view.note.clone(), all_buttons(&view.buttons)];
    let comments = view.comments.iter().map(said);
    lines(about.into_iter().chain(gates).chain(more).chain(comments))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn words(view: serde_json::Value) -> String {
        serde_json::from_value::<View>(view)
            .unwrap()
            .to_plain_text()
    }

    #[test]
    fn a_panel_reads_as_it_looks_without_its_author_doing_anything() {
        let panel = json!({"view": "column", "children": [
            {"view": "pick", "label": "Project", "chosen": 2, "choices": [
                {"label": "web", "value": 1}, {"label": "api", "value": 2},
            ]},
            {"view": "heading", "text": "Failing"},
            {"view": "rows", "rows": [
                {"icon": "failed", "title": "ferry.test.ts", "detail": "2 of 9", "body": "expected 3\ngot 4",
                 "buttons": [{"label": "Fix it", "action": {"does": "fix"}}]},
                {"icon": "file", "title": "dock.ts", "counts": [3, 1], "indent": 1},
            ]},
            {"view": "table", "head": ["Page", "Time"], "rows": [["/", "1.2 s"]]},
            {"view": "meter", "label": "Covered", "percent": 81.4},
        ]});
        assert_eq!(
            words(panel),
            "Project: api (of web, api)\n\
             \n## Failing\n\
             - ferry.test.ts (failed, 2 of 9)\n  expected 3\n  got 4\n  [Fix it]\n  \
             - dock.ts (+3 -1)\n\
             Page | Time\n/ | 1.2 s\n\
             Covered: 81%"
        );
    }

    #[test]
    fn a_row_far_to_the_right_takes_no_more_room_than_it_can_use() {
        let far = json!({"view": "rows", "rows": [{"title": "Far", "indent": u32::MAX}]});
        assert_eq!(words(far), format!("{}- Far", " ".repeat(40)));
    }

    #[test]
    fn a_graph_says_what_is_below_what() {
        let graph = json!({"view": "graph", "boxes": [
            {"id": "a", "title": "Plan"},
            {"id": "b", "below": "a", "title": "Build", "detail": "running"},
        ]});
        assert_eq!(words(graph), "- Plan\n- Build (running, below Plan)");
        let [one, other] = [1, 2].map(|at| format!("0000000001000000000000000{at}"));
        let threads = json!({"view": "graph", "boxes": [
            {"thread": one, "detail": "Needs you"},
            {"thread": other, "below": one},
        ]});
        let says = format!("- thread {one} (Needs you)\n- thread {other} (below {one})");
        assert_eq!(words(threads), says);
    }

    #[test]
    fn what_a_newer_meh_draws_says_so() {
        let newer = words(json!({"view": "hologram"}));
        assert!(newer.contains("Unsupported content"));
    }

    #[test]
    fn row_timing_is_represented_in_words() {
        let waterfall = json!({
            "view": "rows",
            "total_ms": 500,
            "rows": [
                {"title": "db.query", "detail": "SELECT 1", "timing": {"start_ms": 10, "duration_ms": 120}}
            ]
        });
        assert_eq!(
            words(waterfall),
            "- db.query (SELECT 1, 120 ms at +10 ms of 500 ms)"
        );
    }

    #[test]
    fn status_notice_and_copy_field_render_clean_plain_text() {
        assert_eq!(
            words(
                json!({"view": "status", "label": "Public · v2", "tone": "good", "detail": "Expires Jan 30"})
            ),
            "Public · v2 (good, Expires Jan 30)"
        );
        assert_eq!(
            words(json!({"view": "notice", "text": "", "tone": "warn"})),
            ""
        );
        assert_eq!(
            words(
                json!({"view": "notice", "title": "Outdated", "text": "v3 ready", "tone": "warn"})
            ),
            "Outdated (warn)\nv3 ready"
        );
        assert_eq!(
            words(json!({"view": "copy_field", "label": "Link", "value": ""})),
            "Link"
        );
        assert_eq!(
            words(
                json!({"view": "copy_field", "value": "https://a.dev/s/1", "open": "https://a.dev/s/1"})
            ),
            "https://a.dev/s/1 [Copy] [Open]"
        );
    }
}
