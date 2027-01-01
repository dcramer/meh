use crate::formatting::sentence;
use meh_link::{api::profiles::SetProfileEnv, shared::State};
use meh_proto::{id::ProfileId, profile::parse_profile_env};

#[derive(Debug, PartialEq, Eq)]
pub enum PastedEnv {
    One {
        name: String,
        value: String,
    },
    Several {
        changes: Vec<SetProfileEnv>,
        refused: Option<String>,
    },
}

pub fn read(state: &State, profile: ProfileId, text: &str, now_ms: u64) -> Option<PastedEnv> {
    let mut variables = parse_profile_env(text)?;
    if variables.len() == 1 {
        let (name, value) = variables.remove(0);
        return Some(PastedEnv::One { name, value });
    }
    let mut state = state.clone();
    let mut changes = Vec::new();
    let mut refused = Vec::new();
    for (name, value) in variables {
        let change = SetProfileEnv {
            profile,
            name,
            value: Some(value),
        };
        match state.show(&change, now_ms) {
            Ok(()) => changes.push(change),
            Err(error) => refused.push(sentence(&error.to_string())),
        }
    }
    refused.dedup();
    Some(PastedEnv::Several {
        changes,
        refused: (!refused.is_empty()).then(|| refused.join(" ")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::Profile;
    use meh_proto::profile::{Account, Harness, MAX_PROFILE_ENV_ENTRIES};

    fn with_profile() -> (State, ProfileId) {
        let (mut state, id) = (State::default(), ProfileId::made_at(1));
        let profile = Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account: Account::Subscription {
                email: None,
                plan: None,
                organization: None,
            },
            group: None,
        };
        state.profiles.insert(id, profile);
        (state, id)
    }

    #[test]
    fn one_fills_the_fields_and_several_are_added() {
        let (state, id) = with_profile();
        let one = PastedEnv::One {
            name: "A".into(),
            value: "1".into(),
        };
        assert_eq!(read(&state, id, "export A=1", 0), Some(one));
        assert_eq!(read(&state, id, "A", 0), None);

        let set = |name: &str, value: &str| SetProfileEnv {
            profile: id,
            name: name.into(),
            value: Some(value.into()),
        };
        let several = PastedEnv::Several {
            changes: vec![set("A", "1"), set("B", "2")],
            refused: Some("ANTHROPIC_API_KEY can't be set on a profile.".into()),
        };
        let text = "A=1\nANTHROPIC_API_KEY=x\nB=2";
        assert_eq!(read(&state, id, text, 0), Some(several));
    }

    #[test]
    fn several_stop_at_the_most_a_profile_can_have() {
        let (state, id) = with_profile();
        let lines = (0..MAX_PROFILE_ENV_ENTRIES + 3).map(|at| format!("V{at}=1"));
        let text = lines.collect::<Vec<_>>().join("\n");
        let Some(PastedEnv::Several { changes, refused }) = read(&state, id, &text, 0) else {
            panic!("several");
        };
        assert_eq!(changes.len(), MAX_PROFILE_ENV_ENTRIES);
        let most =
            format!("A profile can have at most {MAX_PROFILE_ENV_ENTRIES} environment variables.");
        assert_eq!(refused, Some(most));
    }
}
