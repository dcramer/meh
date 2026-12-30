use crate::{gateway_transfer, worker::Worker};
use axum::Router;
use meh_gateway::{
    Gateway, Routes,
    http::{self, Listed},
};
use std::{io, net::SocketAddr};

fn routes(worker: Option<Worker>) -> Routes {
    http::routes().and(gateway_transfer::routes(worker))
}

pub fn requests() -> Vec<Listed> {
    routes(None).all().to_vec()
}

pub(crate) fn router(gateway: Gateway, worker: Option<Worker>) -> Router {
    http::router(gateway, routes(worker))
}

pub async fn serve(
    gateway: Gateway,
    worker: Option<Worker>,
    addresses: &[SocketAddr],
) -> io::Result<Vec<SocketAddr>> {
    let router = router(gateway.clone(), worker);
    http::serve(gateway, router, addresses).await
}

#[cfg(test)]
mod tests {
    use super::requests;
    use std::{fs, path::Path};

    const WRITE: &str = "MEH_WRITE_TYPES";
    const LIST: &str = "../meh-gateway/src/workflows/requests.txt";

    #[test]
    fn the_list_has_each_request_with_its_scope() {
        let mut all = requests();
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
        let file = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join(LIST);
        if std::env::var_os(WRITE).is_some() {
            fs::write(&file, &list).unwrap();
        }
        let kept = fs::read_to_string(&file).unwrap_or_default();
        assert_eq!(
            kept, list,
            "{LIST} is older. mise types (or {WRITE}=1) writes it"
        );
    }

    #[test]
    fn each_request_there_is_has_somebody_who_answers() {
        let types =
            Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../meh-link/src/api");
        let mut said = vec![];
        let mut paths = vec![types];
        while let Some(path) = paths.pop() {
            if path.is_dir() {
                paths.extend(fs::read_dir(path).unwrap().map(|its| its.unwrap().path()));
                continue;
            }
            if path.ends_with("endpoint.rs") {
                continue;
            }
            let code = fs::read_to_string(path).unwrap();
            for says in ["\nendpoint!(", "\nasks_a_thread!("] {
                let names = code.split(says).skip(1);
                said.extend(names.map(|it| it.split(':').next().unwrap().trim().to_owned()));
            }
        }
        let mut answered: Vec<_> = requests().iter().map(|it| it.name.to_owned()).collect();
        said.sort();
        answered.sort();
        assert!(!said.is_empty());
        assert_eq!(answered, said);
    }
}
