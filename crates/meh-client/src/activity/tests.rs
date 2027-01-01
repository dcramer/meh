use super::*;
use meh_link::api::activity::{Details, PartCounts};
use std::{fmt::Debug, str::FromStr};

const NOW: u64 = 1_797_976_000_000;

fn fixed<T: FromStr<Err: Debug>>(number: u64) -> T {
    format!("{number:026}").parse().unwrap()
}

fn amounts(tokens: u64, commits: u64) -> Amounts {
    Amounts {
        tokens,
        commits,
        ..Amounts::default()
    }
}

#[test]
fn each_range_can_be_asked_for_and_starts_when_a_quarter_hour_does() {
    for range in Range::ALL {
        let asked = Asked {
            range,
            ..Asked::default()
        };
        let since = asked.request(NOW).since;
        assert!(since.starts().iter().all(|at| at % (15 * 60 * 1000) == 0));
        assert!(*since.starts().last().unwrap() <= NOW, "{range:?}");
    }
    assert_eq!(Range::Week.starts(NOW).len(), 7);
    assert_eq!(Range::Month.starts(NOW).len(), 30);
    assert_eq!(Range::Year.starts(NOW).len(), 52);
}

#[test]
fn breakdown_computes_shares_summary_other_expanded_and_search() {
    let part = |id, name: Option<&str>, amounts| Part {
        id: fixed(id),
        name: name.map(str::to_owned),
        amounts,
    };
    let found = Activity {
        has_bounds: true,
        all: Amounts {
            tokens: 1_000,
            commits: 10,
            threads: 20,
            ..Amounts::default()
        },
        projects: vec![
            part(
                1,
                Some("dasengine"),
                Amounts {
                    tokens: 590,
                    threads: 10,
                    ..Amounts::default()
                },
            ),
            part(
                2,
                Some("meh"),
                Amounts {
                    tokens: 360,
                    commits: 8,
                    threads: 4,
                    ..Amounts::default()
                },
            ),
            part(
                3,
                Some("sentry"),
                Amounts {
                    tokens: 15,
                    threads: 1,
                    ..Amounts::default()
                },
            ),
            part(
                4,
                Some("mild"),
                Amounts {
                    tokens: 10,
                    threads: 1,
                    ..Amounts::default()
                },
            ),
            part(
                5,
                Some("junior"),
                Amounts {
                    tokens: 10,
                    threads: 1,
                    ..Amounts::default()
                },
            ),
            part(
                6,
                Some("scope"),
                Amounts {
                    tokens: 10,
                    threads: 1,
                    ..Amounts::default()
                },
            ),
            part(
                7,
                Some("tiny"),
                Amounts {
                    tokens: 5,
                    commits: 2,
                    threads: 2,
                    ..Amounts::default()
                },
            ),
        ],
        ..Activity::default()
    };
    let asked = Asked::default();
    let index = Index::default();
    let shown = breakdown(
        &found,
        &asked,
        &index,
        By::Project,
        Measure::Tokens,
        false,
        "",
    );
    assert_eq!(shown.heading, "Tokens by project");
    assert_eq!(
        shown.summary.as_deref(),
        Some("dasengine and meh accounted for 95% of tokens.")
    );
    assert_eq!(shown.rows.len(), 7);
    assert_eq!(shown.rows[0].name, "dasengine");
    assert_eq!(shown.rows[0].percent.as_deref(), Some("59.0%"));
    assert!(shown.rows[6].is_other);
    assert_eq!(shown.rows[6].name, "Other projects");
    assert_eq!(shown.rows[6].says, "5");
    assert_eq!(shown.rows[6].opens, Opens::Expand);
    assert!(!shown.can_search);
    assert_eq!(shown.toggle_label.as_deref(), Some("Show all projects"));

    let threads_shown = breakdown(
        &found,
        &asked,
        &index,
        By::Project,
        Measure::Threads,
        false,
        "",
    );
    assert!(threads_shown.rows.last().unwrap().is_other);
    assert_eq!(threads_shown.rows.last().unwrap().says, "1");

    let expanded = breakdown(
        &found,
        &asked,
        &index,
        By::Project,
        Measure::Tokens,
        true,
        "",
    );
    assert_eq!(expanded.rows.len(), 7);
    assert!(!expanded.rows[6].is_other);
    assert_eq!(expanded.rows[6].name, "tiny");
    assert_eq!(expanded.toggle_label.as_deref(), Some("Show fewer"));

    let first = &shown.rows[0];
    let only = Asked {
        project: Some(fixed::<meh_proto::id::ProjectId>(1).into()),
        ..asked.clone()
    };
    assert_eq!(first.opens, Opens::Only(Box::new(only), By::Thread));

    let searched = breakdown(
        &found,
        &asked,
        &index,
        By::Project,
        Measure::Tokens,
        true,
        "tiny",
    );
    assert_eq!(searched.rows.len(), 1);
    assert_eq!(searched.rows[0].name, "tiny");
    assert!(!searched.rows[0].is_other);
}

#[test]
fn week_defaults_to_daily_bars_and_clicking_drills_into_hours() {
    let mut asked = Asked::default();
    let starts = Range::Week.starts(NOW);
    let mut periods = vec![Amounts::default(); starts.len()];
    periods[5] = amounts(16_750_000_000, 0);
    periods[6] = amounts(8_750_000_000, 0);
    let found = Activity {
        has_bounds: true,
        starts: starts.clone(),
        periods,
        ..Activity::default()
    };
    let shown = chart(&found, &asked, Measure::Tokens, NOW);
    assert_eq!(shown.heading, "Tokens per day");
    assert!(shown.show_bar_labels);
    assert!(shown.can_filter_time);
    assert_eq!(shown.axis_top, "20B");
    assert_eq!(shown.axis_mid, "10B");
    assert_eq!(shown.bars.len(), 7);
    assert!(shown.bars.iter().all(|bar| bar.mark.is_some()));

    asked.toggle_bar(&shown.bars[5]);
    assert_eq!(asked.granularity, Granularity::Hourly);
    assert_eq!(asked.day_ms, Some(starts[5]));
    let req = asked.request(NOW);
    assert!(req.until_ms.is_some());
    assert!(req.since.starts().len() >= 23 && req.since.starts().len() <= 25);

    asked.set_granularity(Granularity::Daily);
    assert_eq!(asked.granularity, Granularity::Daily);
    assert_eq!(asked.day_ms, None);
    assert!(asked.focus.is_some());
}

#[test]
fn clicking_two_days_in_a_row_never_creates_disjoint_bounds() {
    let mut asked = Asked::default();
    let starts = Range::Week.starts(NOW);
    let periods = vec![amounts(10, 0); starts.len()];
    let found = Activity {
        has_bounds: true,
        starts: starts.clone(),
        periods,
        ..Activity::default()
    };
    let shown = chart(&found, &asked, Measure::Tokens, NOW);
    asked.toggle_bar(&shown.bars[1]);
    asked.toggle_bar(&shown.bars[2]);
    assert_eq!(asked.day_ms, Some(starts[2]));
    assert_eq!(asked.focus, None);
    assert_eq!(asked.granularity, Granularity::Hourly);
}

#[test]
fn an_old_answer_keeps_its_own_dates() {
    let asked_year = Asked {
        range: Range::Year,
        ..Asked::default()
    };
    for range in Range::ALL {
        let starts = range.starts(NOW);
        let mut periods = vec![Amounts::default(); starts.len()];
        *periods.last_mut().unwrap() = amounts(5, 0);
        let found = Activity {
            has_bounds: true,
            starts: starts.clone(),
            periods,
            ..Activity::default()
        };
        let shown = chart(&found, &asked_year, Measure::Tokens, NOW);
        if range == Range::Week {
            assert_eq!(shown.heading, "Tokens per day");
            assert_ne!(shown.description, "Last 52 weeks");
        }
        let scale = PeriodScale::of(&starts);
        let last = *starts.last().unwrap();
        let readout = &shown.bars.last().unwrap().readout;
        assert!(readout.starts_with(&scale.says(last)), "{readout}");
    }
}

#[test]
fn axis_midpoint_is_exact_half_of_top() {
    for (measure, peak, expected_top, expected_mid) in [
        (Measure::Commits, 1, "2", "1"),
        (Measure::Commits, 2, "4", "2"),
        (Measure::Commits, 4, "6", "3"),
        (Measure::Tokens, 7_500, "8k", "4k"),
        (Measure::Tokens, 12_500, "16k", "8k"),
        (Measure::Tokens, 16_750_000_000, "20B", "10B"),
    ] {
        let headroom = if peak == 16_750_000_000 { 1.19 } else { 1.05 };
        let top = nice_ceiling(measure, peak, headroom);
        assert_eq!(top % 2, 0, "peak={peak} top={top}");
        assert_eq!(format_axis(measure, top), expected_top, "peak={peak}");
        assert_eq!(format_axis(measure, top / 2), expected_mid, "peak={peak}");
    }
}

#[test]
fn tiny_nonzero_shares_never_display_as_zero_percent() {
    assert_eq!(share_percent(0, 1_000_000), "0%");
    assert_eq!(share_percent(1, 1_000_000), "<0.01%");
    assert_eq!(share_percent(500, 100_000), "0.50%");
    assert_eq!(share_percent(59_200, 100_000), "59.2%");
}

#[test]
fn all_begins_with_the_first_month_that_has_something() {
    let mut periods = vec![Amounts::default(); MONTHS];
    periods[117] = amounts(5, 0);
    periods[119] = amounts(10, 0);
    let found = Activity {
        has_bounds: true,
        starts: Range::All.starts(NOW),
        periods,
        ..Activity::default()
    };
    let asked = Asked {
        range: Range::All,
        ..Asked::default()
    };
    assert_eq!(
        chart(&found, &asked, Measure::Commits, NOW).bars.len(),
        12,
        "when all are empty"
    );
    let shown = chart(&found, &asked, Measure::Tokens, NOW);
    assert_eq!(shown.bars.len(), 3);
    assert!(shown.bars.iter().all(|bar| bar.mark.is_some()));
    assert!(shown.bars[2].share > shown.bars[0].share);
}

#[test]
fn coverage_reports_positive_percentages_and_distinguishes_old_gateway() {
    let details = Details {
        turns: 100,
        turns_counted: 100,
        turns_with_commits_counted: 100,
        turns_with_blocks_counted: 100,
        priced_tokens: 1_000,
        ..Details::default()
    };
    let full = Activity {
        has_bounds: true,
        all: amounts(1_000, 10),
        details,
        ..Activity::default()
    };
    assert_eq!(coverage(&full), None);

    let old_gateway = Activity {
        has_bounds: false,
        all: amounts(1_000, 10),
        details: Details {
            turns: 1000,
            turns_counted: 1000,
            turns_with_commits_counted: 770,
            turns_blocked: 1,
            turns_with_blocks_counted: 650,
            cost_micros: Some(500_000),
            priced_tokens: 0,
            ..Details::default()
        },
        ..Activity::default()
    };
    assert!(!chart(&old_gateway, &Asked::default(), Measure::Tokens, NOW).can_filter_time);
    let cov = coverage(&old_gateway).unwrap();
    assert_eq!(
        cov.summary,
        "Commits counted for 77% of turns · Safeguards for 65%"
    );
    assert_eq!(
        cov.rows,
        vec![
            ("Steps and messages", "100%".into()),
            ("Commits and line changes", "77%".into()),
            ("Safeguards", "65%".into()),
            ("API pricing", "Unknown".into()),
        ]
    );

    let new_gateway_zero_priced = Activity {
        has_bounds: true,
        ..old_gateway
    };
    let cov = coverage(&new_gateway_zero_priced).unwrap();
    assert_eq!(cov.rows[3], ("API pricing", "0%".into()));
}

#[test]
fn unknown_measures_show_dash_and_not_counted_yet() {
    let found = Activity {
        has_bounds: true,
        details: Details {
            turns: 4,
            turns_counted: 0,
            turns_with_commits_counted: 0,
            ..Details::default()
        },
        ..Activity::default()
    };
    for measure in [Measure::Messages, Measure::Commits] {
        assert_eq!(headline(&found, measure), "–");
        assert_eq!(beside(&found, measure), "not counted yet");
    }
    assert_eq!(agent_facts(&found).len(), 2);
}

#[test]
fn commits_sublabel_is_compact_and_tooltip_has_exact_counts() {
    let found = Activity {
        has_bounds: true,
        details: Details {
            turns: 100,
            turns_with_commits_counted: 77,
            added: 1_096_753,
            removed: 293_181,
            ..Details::default()
        },
        ..Activity::default()
    };
    assert_eq!(beside(&found, Measure::Commits), "+1.1M −293.2k");
    assert_eq!(
        measure_tooltip(&found, Measure::Commits),
        "+1,096,753 −293,181 lines. Commits counted for 77% of turns."
    );
}

#[test]
fn an_answer_is_old_once_a_thread_moved() {
    let mut bench = crate::sidebar::tests::Bench::new();
    let [one, other] = ["One", "Other"].map(|title| bench.thread(title, |_| ()));
    let child = bench.thread("Child", |its| its.parent = Some(one));
    let mut version = |parent| {
        bench.index.threads.get_mut(&child).unwrap().summary.parent = parent;
        Asked::default().version(&bench.index)
    };
    let [below_one, below_other, top_level] = [Some(one), Some(other), None].map(&mut version);
    assert_ne!(below_one, below_other);
    assert_ne!(below_one, top_level);
}

#[test]
fn hidden_space_threads_are_left_out_of_thread_breakdown() {
    let mut bench = crate::sidebar::tests::Bench::new();
    let regulars: Vec<_> = (1..=5)
        .map(|n| bench.thread(&format!("Regular {n}"), |_| ()))
        .collect();
    let mut add_space = |space_n: u64, thread_n: u64, name: &str| {
        let space = meh_proto::id::SpaceId::made_at(space_n);
        let thread = ThreadId::made_at(thread_n);
        let summary = meh_testing::thread_summary(name, ProfileId::made_at(1), 1);
        bench.index.threads.insert(
            thread,
            meh_link::api::Listed::new(bench.worker, space, summary),
        );
        bench.index.spaces.insert(
            space,
            meh_link::api::SpaceSummary {
                thread_id: thread,
                owner_device_id: bench.worker,
                name: name.into(),
                group: None,
                icon: None,
                linked_projects: Default::default(),
                inputs_rev: 1,
                has_begun: true,
                unavailable: false,
                deleting: false,
                memory_hash: None,
                files_rev: 0,
            },
        );
        (space, thread)
    };
    let (home_space, home) = add_space(7, 8, "Home");
    let (_, launch) = add_space(9, 10, "Launch");
    let mut threads = vec![
        Part {
            id: home,
            name: Some("Home".into()),
            amounts: amounts(100, 0),
        },
        Part {
            id: launch,
            name: Some("Launch".into()),
            amounts: amounts(80, 0),
        },
    ];
    for (idx, id) in regulars.iter().enumerate() {
        threads.push(Part {
            id: *id,
            name: Some(format!("Regular {}", idx + 1)),
            amounts: amounts(10, 0),
        });
    }
    let found = Activity {
        has_bounds: true,
        part_counts: PartCounts {
            threads: 7,
            ..PartCounts::default()
        },
        all: amounts(230, 0),
        threads,
        ..Activity::default()
    };
    let run = |index: &Index| {
        breakdown(
            &found,
            &Asked::default(),
            index,
            By::Thread,
            Measure::Tokens,
            false,
            "",
        )
    };
    let on = run(&bench.index);
    assert_eq!(on.total_rows, 7);
    assert_eq!(on.rows[0].name, "Home");
    assert_eq!(on.rows[1].name, "Launch");
    assert!(on.rows.last().is_some_and(|row| row.is_other));

    bench.index.spaces.get_mut(&home_space).unwrap().deleting = true;
    let deleting = run(&bench.index);
    assert_eq!(deleting.total_rows, 6);
    assert_eq!(deleting.rows[0].name, "Launch");
    assert!(deleting.rows.iter().all(|row| !row.is_other));
}

#[test]
fn a_space_does_not_shrink_project_shares_or_inflate_other_projects() {
    let part = |id, tokens| Part {
        id: fixed(id),
        name: Some(format!("Project {id}")),
        amounts: amounts(tokens, 0),
    };
    let tokens = [20, 15, 15, 15, 10, 10, 10];
    let projects: Vec<_> = tokens
        .into_iter()
        .enumerate()
        .map(|(at, tokens)| part(at as u64 + 1, tokens))
        .collect();
    let found = Activity {
        has_bounds: true,
        all: amounts(102, 0),
        projects_and_chats_total: Some(amounts(95, 0)),
        projects,
        ..Activity::default()
    };
    let shown = breakdown(
        &found,
        &Asked::default(),
        &Index::default(),
        By::Project,
        Measure::Tokens,
        false,
        "",
    );
    let other = shown.rows.last().unwrap();
    assert!(other.is_other);
    assert_eq!(other.name, "Other projects");
    assert_eq!(other.says, "10");
    assert_eq!(shown.rows[0].percent.as_deref(), Some("21.1%"));
    assert_eq!(
        headline(&found, Measure::Tokens),
        found.all.tokens.to_string()
    );
}

#[test]
fn other_row_larger_than_top_row_rescales_shares_within_unit_interval() {
    let part = |id, tokens| Part {
        id: fixed(id),
        name: Some(format!("Thread {id}")),
        amounts: amounts(tokens, 0),
    };
    let tokens = [100, 80, 60, 60, 50, 50, 50];
    let threads: Vec<_> = tokens
        .into_iter()
        .enumerate()
        .map(|(at, tokens)| part(at as u64 + 1, tokens))
        .collect();
    let found = Activity {
        has_bounds: true,
        part_counts: PartCounts {
            threads: 20,
            ..PartCounts::default()
        },
        all: amounts(800, 0),
        threads,
        ..Activity::default()
    };
    let shown = breakdown(
        &found,
        &Asked::default(),
        &Index::default(),
        By::Thread,
        Measure::Tokens,
        false,
        "",
    );
    assert_eq!(shown.rows.len(), MOST_ROWS + 1);
    for row in &shown.rows {
        assert!(
            row.share > 0.0 && row.share <= 1.0,
            "{} share {}",
            row.name,
            row.share
        );
    }
    assert_eq!(shown.rows[0].share, 0.25);
    let other = shown.rows.last().unwrap();
    assert!(other.is_other);
    assert_eq!(other.name, "Other threads");
    assert_eq!(other.says, "400");
    assert_eq!(other.percent.as_deref(), Some("50.0%"));
    assert_eq!(other.share, 1.0);

    let only_other = Activity {
        has_bounds: true,
        part_counts: PartCounts {
            threads: 10,
            ..PartCounts::default()
        },
        all: amounts(500, 0),
        ..Activity::default()
    };
    let shown_only_other = breakdown(
        &only_other,
        &Asked::default(),
        &Index::default(),
        By::Thread,
        Measure::Tokens,
        false,
        "",
    );
    assert_eq!(shown_only_other.rows.len(), 1);
    assert!(shown_only_other.rows[0].is_other);
    assert_eq!(shown_only_other.rows[0].share, 1.0);
}
