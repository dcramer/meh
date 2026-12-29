use meh_link::cli_error::CliError;
use serde::{Deserialize, de::DeserializeOwned};

pub fn link(said: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Invites {
        link: String,
    }
    read::<Invites>(said).map(|it| it.link)
}

pub fn problem(said: &str) -> Option<CliError> {
    #[derive(Deserialize)]
    struct Failed {
        error: CliError,
    }
    read::<Failed>(said).map(|it| it.error)
}

fn read<T: DeserializeOwned>(said: &str) -> Option<T> {
    let starts = said.match_indices('{').map(|(at, _)| at);
    let mut at_a_line = starts.filter(|&at| at == 0 || said[..at].ends_with('\n'));
    at_a_line.find_map(|at| {
        let mut read = serde_json::Deserializer::from_str(&said[at..]).into_iter();
        read.next()?.ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_found_among_what_else_was_printed() {
        let said = "Welcome {back}\n{ not json\n{\n  \"link\": \"https://10.0.0.2:7433\"\n}\nbye\n";
        assert_eq!(link(said).as_deref(), Some("https://10.0.0.2:7433"));
        assert_eq!(problem(said), None);

        let said = "wsl: a warning\n{\"error\":{\"exit\":\"failed\",\"text\":\"it's full\"}}\n";
        assert_eq!(problem(said), Some("it's full".into()));
        assert_eq!(link(said), None);
        assert_eq!(link(""), None);
    }
}
