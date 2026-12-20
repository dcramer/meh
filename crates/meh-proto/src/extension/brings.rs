use super::{Package, ours_in};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brings {
    pub tools: Option<Tools>,
    pub screens: bool,
    pub panel: bool,
    pub page: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tools {
    pub server: String,
}

impl Package {
    pub fn brings(&self) -> Brings {
        let ours = ours_in(&self.manifest).ok();
        let program = self.program().ok().flatten();
        Brings {
            tools: program.map(|program| Tools {
                server: program.name,
            }),
            screens: ours.as_ref().is_some_and(|it| it.screens.is_some()),
            panel: ours.as_ref().is_some_and(|it| it.panel.is_some()),
            page: ours.as_ref().is_some_and(|it| it.page.is_some()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::SERVERS;
    use serde_json::json;

    #[test]
    fn what_one_brings_is_read_from_its_files_and_not_from_what_it_says() {
        let its = |ours: serde_json::Value| {
            let manifest = json!({"extensions": {"tools.meh": ours}});
            Package::new(manifest.to_string(), "")
        };
        let part = json!({"name": "Toy", "icon": "box"});
        let mut it = its(json!({"api": 1, "screens": part, "tools": ["fly"]}));
        assert!(it.brings().tools.is_none() && it.brings().screens);
        let servers = json!({"mcpServers": {"toy": {"command": "node"}}});
        it.files
            .insert(SERVERS.to_owned(), servers.to_string().into());
        let server = "toy".to_owned();
        let all = Brings {
            tools: Some(Tools { server }),
            screens: true,
            panel: false,
            page: false,
        };
        assert_eq!(it.brings(), all);
        assert!(its(json!({"api": 1, "panel": part})).brings().panel);
        assert!(its(json!({"api": 1, "page": part})).brings().page);
        assert_eq!(Package::new("{", "").brings(), Brings::default());
    }
}
