mod services;
mod sessions;

use super::*;

#[test]
fn each_other_kind_of_account_is_for_one_harness() {
    assert_eq!(one_that_takes(AlsoTakes::ChatGptPlan), Harness::Codex);
    let cloud = one_that_takes(AlsoTakes::CloudProject);
    assert_eq!(cloud, Harness::Antigravity);
}

#[test]
fn each_agent_that_comes_with_meh_runs_in_mehd() {
    assert_eq!(NATIVE.map(|its| its.of), Harness::IN_MEH);
}
