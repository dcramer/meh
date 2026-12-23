use meh_client::{
    credits::{LICENSE, LICENSES, changelog, credits},
    look::{Look, Theme},
    words,
};
use meh_link::release::Channel;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(tag = "for", rename_all = "snake_case")]
enum Ask {
    About,
    Credits { theme: Theme, dark: bool },
    Licenses { search: String },
    License { package: usize },
}

pub fn answer(asked: &str) -> Option<String> {
    let said = match serde_json::from_str(asked).ok()? {
        Ask::About => {
            json!({"changelog": changelog(Channel::built_for()), "license": LICENSE})
        }
        Ask::Credits { theme, dark } => json!(credits(&Look::of(theme, dark))),
        Ask::Licenses { search } => licenses(&search),
        Ask::License { package } => license(package)?,
    };
    Some(said.to_string())
}

fn licenses(search: &str) -> Value {
    let groups = LICENSES.search(search).into_iter().map(|group| {
        let packages = group.packages.into_iter().map(|at| {
            let package = &LICENSES.packages[at];
            json!({
                "package": at,
                "name": package.name,
                "version": package.version,
                "license": package.license,
            })
        });
        json!({"name": group.name, "packages": packages.collect::<Vec<_>>()})
    });
    let count = words::count(LICENSES.packages.len() as u64, "package");
    json!({"groups": groups.collect::<Vec<_>>(), "prompt": format!("Search {count}")})
}

fn license(at: usize) -> Option<Value> {
    let package = LICENSES.packages.get(at)?;
    let texts: Vec<_> = LICENSES.texts(package).collect();
    Some(json!({"note": package.note(), "texts": texts}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(asked: Value) -> Value {
        serde_json::from_str(&answer(&asked.to_string()).unwrap()).unwrap()
    }

    #[test]
    fn a_package_that_was_found_has_its_license() {
        let found = ask(json!({"for": "licenses", "search": "androidx.compose.ui:ui-text"}));
        let package = &found["groups"][0]["packages"][0];
        assert_eq!(package["name"], "androidx.compose.ui:ui-text");
        let its = ask(json!({"for": "license", "package": package["package"]}));
        let text = its["texts"][0].as_str().unwrap();
        assert!(text.contains("Apache License"), "{text}");
        let past_the_end = json!({"for": "license", "package": LICENSES.packages.len()});
        assert_eq!(answer(&past_the_end.to_string()), None);
    }

    #[test]
    fn the_credits_have_an_icon_the_apps_can_draw() {
        let all = ask(json!({"for": "credits", "theme": "system", "dark": true}));
        for star in all["starring"].as_array().unwrap() {
            let icon = star["icon"].as_str().unwrap();
            let at = format!("../../ios/Meh/Assets.xcassets/Icons/{icon}.imageset/{icon}.svg");
            assert!(std::path::Path::new(&at).exists(), "{icon}");
        }
    }
}
