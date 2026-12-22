use super::{Package, Server, ours_in};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brings {
    pub agent: bool,
    pub provider: bool,
    pub tools: Option<Tools>,
    pub screens: bool,
    pub panel: bool,
    pub page: bool,
    pub page_of_account: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tools {
    pub server: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

impl Brings {
    pub fn is_nothing(&self) -> bool {
        *self == Self::default()
    }
}

impl Package {
    pub fn brings(&self) -> Brings {
        let ours = ours_in(&self.manifest).ok();
        let server = self.server().ok().flatten();
        Brings {
            agent: ours.as_ref().is_some_and(|it| it.agent.is_some()),
            provider: ours.as_ref().is_some_and(|it| it.provider.is_some()),
            tools: server.map(|server| match server {
                Server::Program(it) => Tools {
                    server: it.name,
                    host: None,
                },
                Server::Service(it) => Tools {
                    host: Some(it.host().to_owned()),
                    server: it.name,
                },
            }),
            screens: ours.as_ref().is_some_and(|it| it.screens.is_some()),
            panel: ours.as_ref().is_some_and(|it| it.panel.is_some()),
            page: ours
                .as_ref()
                .is_some_and(|it| it.page_of_a_project().is_some()),
            page_of_account: ours
                .as_ref()
                .is_some_and(|it| it.page_of_its_account().is_some()),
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
            agent: false,
            provider: false,
            tools: Some(Tools { server, host: None }),
            screens: true,
            panel: false,
            page: false,
            page_of_account: false,
        };
        assert_eq!(it.brings(), all);
        assert!(its(json!({"api": 1, "panel": part})).brings().panel);
        assert!(its(json!({"api": 1, "page": part})).brings().page);
        let page = json!({"name": "Toy", "of": "account"});
        let brings = its(json!({"api": 3, "page": page})).brings();
        assert!(brings.page_of_account && !brings.page);
        assert_eq!(Package::new("{", "").brings(), Brings::default());
    }
}
