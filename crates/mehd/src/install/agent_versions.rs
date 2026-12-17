use meh_link::release::Version;
use meh_proto::profile::Harness;

pub const TAKES_SERVERS_ON_STDIN: Version = Version::new(2, 1, 326);
pub const TAKES_SETTINGS_ON_STDIN: Version = Version::new(2, 1, 327);
const ONE_PROCESS_LEAVES_ANOTHERS_THREADS_ALONE: Version = Version::new(1, 5, 28);

struct Needs {
    alias: &'static str,
    model: &'static str,
    name: &'static str,
    version: Version,
}

const CLAUDE_MODELS: [Needs; 5] = [
    Needs {
        alias: "opus",
        model: "claude-opus-5-5",
        name: "Opus 5.5",
        version: Version::new(2, 1, 280),
    },
    Needs {
        alias: "sonnet",
        model: "claude-sonnet-5-5",
        name: "Sonnet 5.5",
        version: Version::new(2, 1, 284),
    },
    Needs {
        alias: "haiku",
        model: "claude-haiku-5-5",
        name: "Haiku 5.5",
        version: Version::new(2, 1, 293),
    },
    Needs {
        alias: "fable",
        model: "claude-fable-5-2",
        name: "Fable 5.2",
        version: Version::new(2, 1, 321),
    },
    Needs {
        alias: "claude-fable-5-1",
        model: "claude-fable-5-1",
        name: "Fable 5.1",
        version: Version::new(2, 1, 257),
    },
];

pub fn oldest(of: Harness) -> Version {
    match of {
        Harness::ClaudeCode => Version::new(2, 1, 219),
        Harness::Codex => Version::new(0, 150, 0),
        Harness::Antigravity => ONE_PROCESS_LEAVES_ANOTHERS_THREADS_ALONE,
    }
}

fn needs(of: Harness, model: &str) -> Option<&'static Needs> {
    let model = model.trim_end_matches("[1m]");
    let is_it = |needs: &&Needs| model == needs.alias || model.starts_with(needs.model);
    CLAUDE_MODELS
        .iter()
        .find(is_it)
        .filter(|_| of == Harness::ClaudeCode)
}

pub fn needed(of: Harness, model: Option<&str>) -> Version {
    let model = model.and_then(|model| needs(of, model));
    model.map_or(oldest(of), |needs| needs.version)
}

pub fn needed_for_all(of: Harness) -> Version {
    let models = CLAUDE_MODELS.iter().map(|needs| needs.version);
    let most = models.filter(|_| of == Harness::ClaudeCode).max();
    most.unwrap_or(oldest(of))
}

pub fn too_old_for(of: Harness, own: Version) -> Vec<&'static str> {
    if own < oldest(of) {
        return vec!["meh"];
    }
    let models = CLAUDE_MODELS.iter().filter(|_| of == Harness::ClaudeCode);
    let newer = models.filter(|needs| needs.version > own);
    newer.map(|needs| needs.name).collect()
}

pub fn name(of: Harness, model: Option<&str>) -> &'static str {
    let model = model.and_then(|model| needs(of, model));
    model.map_or("meh", |needs| needs.name)
}

pub fn read(said: &str) -> Option<Version> {
    said.split_whitespace().find_map(|word| {
        let release = word.split(['-', '+']).next()?;
        release.parse().ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_agent_says_its_version_in_its_own_way() {
        let read = |said| read(said).map(|version| version.to_string());
        assert_eq!(read("2.1.348 (Claude Code)").as_deref(), Some("2.1.348"));
        assert_eq!(read("codex-cli 0.178.0\n").as_deref(), Some("0.178.0"));
        assert_eq!(
            read("codex-cli 0.180.0-alpha.2").as_deref(),
            Some("0.180.0")
        );
        assert_eq!(read("1.5.32\n").as_deref(), Some("1.5.32"));
        assert_eq!(read("Volta error: Node is not available"), None);
    }

    #[test]
    fn a_new_model_needs_a_new_agent_however_its_asked_for() {
        let claude = |model| needed(Harness::ClaudeCode, Some(model)).to_string();
        for model in ["opus", "opus[1m]", "claude-opus-5-5", "claude-opus-5-5[1m]"] {
            assert_eq!(claude(model), "2.1.280", "{model}");
        }
        assert_eq!(claude("claude-haiku-5-5-20261101"), "2.1.293");
        for model in ["default", "claude-opus-5", "something-new"] {
            assert_eq!(claude(model), "2.1.219", "{model}");
        }
        let codex = needed(Harness::Codex, Some("opus"));
        assert_eq!(codex, oldest(Harness::Codex));
    }

    #[test]
    fn an_old_agent_is_too_old_for_some_models_or_for_meh() {
        let claude = |version: &str| too_old_for(Harness::ClaudeCode, version.parse().unwrap());
        assert_eq!(claude("2.1.300"), ["Fable 5.2"]);
        assert_eq!(claude("2.1.284"), ["Haiku 5.5", "Fable 5.2"]);
        assert!(claude("2.1.321").is_empty());
        assert_eq!(claude("2.1.218"), ["meh"]);
        let codex = |version: &str| too_old_for(Harness::Codex, version.parse().unwrap());
        assert!(codex("0.150.0").is_empty());
        assert_eq!(codex("0.149.0"), ["meh"]);
    }

    #[test]
    fn no_model_needs_less_than_meh_does() {
        for needs in &CLAUDE_MODELS {
            assert!(needs.version >= oldest(Harness::ClaudeCode));
            assert!(needs.version <= needed_for_all(Harness::ClaudeCode));
        }
    }
}
