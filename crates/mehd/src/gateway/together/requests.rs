use super::{
    checking, devices as its_devices, news, notifications as its_notifications, offers, setting_up,
    signing_in, threads as its_threads, views,
};
use crate::gateway::{
    components::{
        agents, connectors, devices, exports, extensions, github, members, notifications, programs,
        projects, skills, threads, todos, updates, usage,
    },
    shared::{api::Routes, settings},
};

pub fn routes() -> Routes {
    Routes::default()
        .and(agents::routes())
        .and(checking::routes())
        .and(connectors::routes())
        .and(devices::routes())
        .and(its_devices::routes())
        .and(exports::routes())
        .and(extensions::routes())
        .and(github::routes())
        .and(members::routes())
        .and(news::routes())
        .and(notifications::routes())
        .and(its_notifications::routes())
        .and(offers::routes())
        .and(programs::routes())
        .and(projects::routes())
        .and(setting_up::routes())
        .and(signing_in::routes())
        .and(settings::routes())
        .and(skills::routes())
        .and(threads::routes())
        .and(its_threads::routes())
        .and(updates::routes())
        .and(usage::routes())
        .and(todos::routes())
        .and(views::routes())
}

#[cfg(test)]
mod tests {
    use crate::gateway::http;
    use std::{fs, path::Path};

    const WRITE: &str = "MEH_WRITE_TYPES";
    const LIST: &str = "src/gateway/together/requests.txt";

    #[test]
    fn the_list_has_each_request_with_its_scope() {
        let mut all = http::requests();
        all.sort_by_key(|it| (it.path, it.method.to_string()));
        let lines = all.iter().map(|it| {
            let (method, path, scope) = (it.method.as_str(), it.path, it.scope.name());
            let size = match it.most {
                None => " any size".to_owned(),
                Some(most) if most > 64 * 1024 => format!(" {} MB", most.div_ceil(1024 * 1024)),
                Some(_) => String::new(),
            };
            format!("{method:<6} {path:<32} {scope:<8} {}{size}\n", it.name)
        });
        let list: String = lines.collect();
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(LIST);
        if std::env::var_os(WRITE).is_some() {
            fs::write(&file, &list).unwrap();
        }
        let kept = fs::read_to_string(&file).unwrap_or_default();
        assert_eq!(kept, list, "{LIST} is older. {WRITE}=1 writes it");
    }

    #[test]
    fn each_request_there_is_has_somebody_who_answers() {
        let types = Path::new(env!("CARGO_MANIFEST_DIR")).join("../meh-link/src/api");
        let mut said = vec![];
        for file in fs::read_dir(types).unwrap() {
            let path = file.unwrap().path();
            if path.is_dir() || path.ends_with("endpoint.rs") {
                continue;
            }
            let code = fs::read_to_string(path).unwrap();
            for says in ["\nendpoint!(", "\nasks_a_thread!("] {
                let names = code.split(says).skip(1);
                said.extend(names.map(|it| it.split(':').next().unwrap().trim().to_owned()));
            }
        }
        let mut answered: Vec<_> = http::requests()
            .iter()
            .map(|it| it.name.to_owned())
            .collect();
        said.sort();
        answered.sort();
        assert!(!said.is_empty());
        assert_eq!(answered, said);
    }
}
