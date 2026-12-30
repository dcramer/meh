use super::*;

fn names(script: &str) -> String {
    let all = commands_in(script).each.into_iter().map(|ran| ran.name);
    all.collect::<Vec<_>>().join(", ")
}

fn are(all: &[(&str, &str)]) {
    for (script, expected) in all {
        assert_eq!(names(script), *expected, "{script}");
    }
}

#[test]
fn a_command_is_its_program_and_what_that_does() {
    are(&[
        ("cargo nextest run --locked -p mehd", "cargo nextest"),
        ("cargo +nightly --config x=1 fmt", "cargo fmt"),
        ("./dev test --staged", "./dev test"),
        ("git -C ../else -c a.b=c push origin main", "git push"),
        ("git --no-pager log -5", "git log"),
        ("gh pr view 12 --json title", "gh pr view"),
        ("gh -R acme/shop run watch 5", "gh run watch"),
        ("gh api repos/acme/shop", "gh api"),
        ("npm run check", "npm run check"),
        ("npm --prefix web test", "npm test"),
        ("docker compose -f dev.yml up -d", "docker compose up"),
        ("make -j 8 all", "make all"),
        ("make -j test", "make test"),
        ("make -C lib CC=clang test", "make test"),
        ("rg -n 'a && b | c' src", "rg"),
        ("/usr/bin/python3 tools/run.py", "python3"),
        ("target/debug/deps/mehd-0123456789abcdef --list", "mehd"),
        ("scripts/build.sh fast", "build.sh"),
        ("./build 01KDXW", "./build"),
        ("git", "git"),
        ("git checkout-index", "git checkout-index"),
        ("sleep 30", "sleep"),
    ]);
    assert_eq!(commands_in("./dev test").each[0].program, "dev");
}

#[test]
fn it_sees_through_what_only_runs_another() {
    are(&[
        ("A=1 B='x y' cargo test", "cargo test"),
        ("env -u HOME A=1 cargo test", "cargo test"),
        (
            "sudo -u root systemctl --user restart mehd",
            "systemctl restart",
        ),
        ("timeout -k 5 600 nice -n 10 ./dev test", "./dev test"),
        ("timeout 1.5m cargo test", "cargo test"),
        ("time cargo build", "cargo build"),
        ("bash -lc 'cd x && cargo test'", "cargo test"),
        ("/bin/sh -c \"sh -c 'git push'\"", "git push"),
        ("bash -o pipefail -c 'cargo test | tail'", "cargo test"),
        ("bash -x scripts/build.sh", "build.sh"),
        ("npx tsc --noEmit", "tsc"),
        ("uv run --with x pytest -q", "pytest"),
        ("python -m pytest tests", "pytest"),
        ("pnpm exec vitest run", "vitest"),
        (
            "mise x -- cargo nextest run --locked --workspace",
            "cargo nextest",
        ),
        ("mise exec -- node scripts/test.mjs", "node"),
        ("mise x -C web/conversation -- npm test", "npm test"),
        ("mise x", "mise x"),
        ("mise run build", "mise run build"),
        ("ls | xargs -n 1 -I {} git add {}", "ls"),
        ("command -v cargo", "which"),
        ("sudo", "sudo"),
    ]);
}

#[test]
fn what_only_prepares_is_left_out_unless_its_all_there_is() {
    are(&[
        ("cd x && cargo test", "cargo test"),
        (
            "export A=1; mkdir -p out; cargo run > out/log 2>&1",
            "cargo run",
        ),
        ("cargo test 2>&1 | tail -50", "cargo test"),
        ("echo '{}' | jq .", "jq"),
        (
            "git add -A && git commit -m x && git push",
            "git add, git commit, git push",
        ),
        ("cargo test a || cargo test b", "cargo test"),
        ("cd x", "cd"),
        ("echo hi && cd ..", "echo, cd"),
        ("cargo build & cargo test; wait", "cargo build, cargo test"),
        ("(cd x && make test) && ls", "make test, ls"),
        ("[ -f x ] && [[ a == b && -n c ]] && ls", "ls"),
        (
            "out=$(cargo test 2>&1); echo \"$out\" | tail",
            "cargo test, tail",
        ),
        ("echo \"$(git rev-parse HEAD)\"", "git rev-parse"),
        ("A=1", ""),
        ("", ""),
    ]);
}

#[test]
fn a_script_of_many_lines_is_read_to_its_end() {
    are(&[
        ("# first\ncargo fmt \\\n  --all # then\nls", "cargo fmt, ls"),
        (
            "if cargo test; then git push; else exit 1; fi",
            "cargo test, git push",
        ),
        ("for f in a b $(ls); do node $f; done", "ls, node"),
        ("while ! curl -s x; do sleep 1; done", "curl, sleep"),
        (
            "cat > a.sh <<'EOF'\nrm -rf / && git push\nEOF\nbash a.sh",
            "cat, a.sh",
        ),
        ("python3 - <<EOF\nit's (\nEOF", "python3"),
        (
            "git commit -m \"$(cat <<'EOF'\nIt's (half\nEOF\n)\" && git push",
            "git commit, git push",
        ),
        ("diff <(ls a) <(ls b)", "diff"),
        ("jq . <<< '{}'", "jq"),
        ("cargo test &> log", "cargo test"),
    ]);
}

#[test]
fn what_cant_be_read_has_no_name_instead_of_a_wrong_one() {
    are(&[
        ("$RUNNER test", ""),
        ("\"$BIN/mehd\" serve", "mehd"),
        ("git $VERB", "git"),
        ("git 'unfinished", ""),
        ("go() { cargo test; }; go", ""),
        ("((a++))", ""),
        ("case x in x) git push;; esac", ""),
        ("cargo test; case x in x) ls;; esac", "cargo test"),
        ("C:\\tools\\made.exe", ""),
    ]);
    let long = (0..100).map(|n| format!("run-{n};")).collect::<String>();
    assert_eq!(commands_in(&long).each.len(), MOST);
}

#[test]
fn a_name_never_has_a_value_in_it_that_came_after_an_option() {
    are(&[
        ("kubectl --token s3cret get pods", "kubectl"),
        ("kubectl --token=s3cret get pods", "kubectl get"),
        ("kubectl -n shop get pods", "kubectl get"),
        ("gh pr --secret s3cret view", "gh pr"),
        ("git --unknown s3cret push", "git"),
        ("sudo --unknown s3cret git push", "sudo"),
        ("npx --unknown s3cret tsc", "npx"),
        ("uv run --unknown s3cret pytest", "uv run"),
        ("bash --rcfile s3cret -c 'git push'", "bash"),
        ("gh api s3cret", "gh api"),
        ("deploy s3cret", "deploy"),
        ("./deploy s3cret", "./deploy s3cret"),
        ("./deploy --token s3cret", "./deploy"),
        ("./deploy S3cret", "./deploy"),
        ("./deploy s3cret_of_mine", "./deploy"),
        ("npm run abcdefghijklmnopqrstuvwxyz", "npm run"),
        ("make -j8 -C../lib test", "make test"),
    ]);
}

#[test]
fn a_hostile_script_has_no_name_and_costs_little() {
    let within = |script: String, _| {
        let quoted = script.replace('\\', "\\\\").replace('"', "\\\"");
        format!("bash -c \"{quoted}\"")
    };
    let deep = |times| (0..times).fold("cargo test".to_owned(), within);
    assert_eq!(names(&deep(5)), "cargo test");
    assert_eq!(names(&deep(8)), "");
    let many = 10_000;
    for (start, middle, end) in [
        ("$(", "cargo test", ")"),
        ("\"$(", "cargo test", ")\""),
        ("<(", "cargo test", ")"),
        ("sudo ", "cargo test", ""),
        ("uv run ", "cargo test", ""),
        ("python -m ", "cargo test", ""),
        ("echo | ", "cargo test", ""),
        ("echo $(ls) | ", "cargo test", ""),
        ("A=1 ", "cargo test", ""),
        ("`echo ", "cargo test", "`"),
    ] {
        let script = [&start.repeat(many), middle, &end.repeat(many)].concat();
        assert_eq!(names(&script), "", "{start}");
        let beside = format!("git push; {script}");
        assert_eq!(names(&beside), "", "git push; {start}");
    }
    assert_eq!(names(&format!("cargo test # {}", "x".repeat(70_000))), "");
    let wrapped = format!("{}cargo test", "sudo ".repeat(4000));
    assert_eq!(names(&wrapped), "cargo test");
}

#[test]
fn it_counts_all_that_ran_also_the_same_one_twice() {
    for (script, expected) in [
        ("cargo clippy && cargo test", 2),
        ("cargo test -p a; cargo test -p b", 2),
        ("bash -c 'git fetch && git rebase'", 2),
        ("cd x", 1),
        ("", 0),
    ] {
        assert_eq!(commands_in(script).count, Some(expected), "{script}");
    }
}

#[test]
fn one_is_only_one_if_nothing_else_could_have_run() {
    for script in [
        "cd x && cargo test",
        "A=1 cargo test 2>&1 | tail -50",
        "cargo test | grep -E 'FAILED|error' | sort | tail -5",
        "bash -lc 'cd x && timeout 60 cargo test | tail'",
        "out=$(cargo test); echo \"$out\"",
        "cargo test --manifest-path \"$(pwd)/Cargo.toml\"",
        "cargo test > \"$LOG\" || echo failed",
        "cargo test <<'EOF'\nfor f in *; do ls; done\nEOF",
    ] {
        assert_eq!(commands_in(script).count, Some(1), "{script}");
    }
    for script in [
        "for i in 1 2 3; do cargo test; done",
        "while true; do cargo test; done",
        "until cargo test; do :; done",
        "if cd x; then cargo test; fi",
        "[ -f x ] && cargo test",
        "cargo test | xargs cargo fmt",
        "echo a b | xargs cargo test",
        "cargo test | node report.js",
        "cargo test | head -5",
        "cargo test | grep -q FAILED",
        "cargo test | grep --max-count=1 FAILED",
        "cargo test $(git diff --name-only)",
        "cargo test `git diff`",
        "cargo test <(git diff)",
        "cargo test &",
        "$RUNNER && cargo test",
        "cargo test; $RUNNER",
        "cargo test; case x in x) ls;; esac",
        "cargo test; function go { ls; }",
        "go() { ls; }; cargo test",
        "echo $(ls 'unfinished) && cargo test",
        "cargo test && eval \"$MORE\"",
        "bash -c \"$MORE\" && cargo test",
        "bash <<EOF\ncargo test\ncargo fmt\nEOF",
        "echo cargo fmt | bash",
        "bash \"$SCRIPT\"; cargo test",
    ] {
        assert_eq!(commands_in(script).count, None, "{script}");
    }
}
