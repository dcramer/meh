use super::Scope;
use crate::pairing::Bytes;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::Method;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use std::{fmt::Display, marker::PhantomData, str::FromStr};

pub(super) const USUAL_MOST: usize = 16 * 1024;

pub(super) mod sealed {
    pub trait Sealed {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Means {
    Done,
    Made,
    Begun,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    pub mime: String,
    pub bytes: Bytes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct Live<T>(#[serde(skip)] PhantomData<fn() -> T>);

#[derive(Clone, Debug, PartialEq)]
pub struct BeforeV2 {
    pub path: String,
    pub body: Option<Value>,
}

impl BeforeV2 {
    pub fn read_at(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            body: None,
        }
    }

    pub fn sent_to(path: &str, body: Value) -> Self {
        Self {
            path: path.to_owned(),
            body: Some(body),
        }
    }
}

pub trait Endpoint: Serialize + DeserializeOwned + Send + Sync + 'static + sealed::Sealed {
    type Answer: Serialize + DeserializeOwned + Send + 'static;

    const NAME: &'static str;
    const METHOD: Method;
    const PATH: &'static str;
    const SCOPE: Scope;
    const MOST: usize = USUAL_MOST;
    const MEANS: Means = Means::Done;
    const SENDS_A_FILE: bool = false;

    fn in_path(&self) -> Vec<(&'static str, String)>;

    fn read_in_path(name: &str, text: &str) -> Result<Value, String>;

    fn before_v2(&self) -> Option<BeforeV2> {
        None
    }

    fn skips_v2(&self) -> bool {
        false
    }
}

macro_rules! endpoint {
    (
        $request:ident: $method:ident $path:literal ($($field:ident),*), $scope:ident => $answer:ty
        $({ $($more:tt)* })?
    ) => {
        const _: () = assert!(
            $crate::api::endpoint::fits($path, &[$(stringify!($field)),*]),
            "the path starts with /v2/ and has each of these fields, in this order"
        );

        impl $crate::api::endpoint::sealed::Sealed for $request {}

        impl $crate::api::endpoint::Endpoint for $request {
            type Answer = $answer;

            const NAME: &'static str = stringify!($request);
            const METHOD: reqwest::Method = reqwest::Method::$method;
            const PATH: &'static str = $path;
            const SCOPE: $crate::api::Scope = $crate::api::Scope::$scope;

            fn in_path(&self) -> Vec<(&'static str, String)> {
                vec![$((stringify!($field), self.$field.to_string())),*]
            }

            fn read_in_path(name: &str, text: &str) -> Result<serde_json::Value, String> {
                $(if name == stringify!($field) {
                    return $crate::api::endpoint::read_field(|it: &Self| &it.$field, text);
                })*
                Err(format!("{name} isn't in the path, but was {text}"))
            }

            $($($more)*)?
        }
    };
}
pub(super) use endpoint;

pub(super) const fn fits(path: &str, fields: &[&str]) -> bool {
    let path = path.as_bytes();
    let Some((b"/v2/", _)) = path.split_at_checked(4) else {
        return false;
    };
    let (mut at, mut found) = (0, 0);
    while at < path.len() {
        if path[at] == b'}' {
            return false;
        }
        if path[at] == b'{' {
            if found == fields.len() || path[at - 1] != b'/' {
                return false;
            }
            let field = fields[found].as_bytes();
            let mut of = 0;
            while of < field.len() {
                at += 1;
                if at == path.len() || path[at] != field[of] {
                    return false;
                }
                of += 1;
            }
            at += 1;
            if at >= path.len() || path[at] != b'}' {
                return false;
            }
            if at + 1 < path.len() && path[at + 1] != b'/' {
                return false;
            }
            found += 1;
        }
        at += 1;
    }
    found == fields.len()
}

pub(super) fn read_field<E, T>(_: fn(&E) -> &T, text: &str) -> Result<Value, String>
where
    T: FromStr<Err: Display> + Serialize,
{
    let field: T = text.parse().map_err(|error: T::Err| error.to_string())?;
    serde_json::to_value(field).map_err(|error| error.to_string())
}

#[derive(Debug, PartialEq)]
pub struct Written {
    pub path: String,
    pub body: Option<Vec<u8>>,
}

fn is_in_the_query<E: Endpoint>() -> bool {
    E::METHOD == Method::GET || E::SENDS_A_FILE
}

pub fn write<E: Endpoint>(asked: &E) -> Result<Written, String> {
    let mut path = E::PATH.to_owned();
    let Value::Object(mut fields) = serde_json::to_value(asked).map_err(|it| it.to_string())?
    else {
        return Err(format!("{} has no fields", E::NAME));
    };
    for (name, text) in asked.in_path() {
        if ["", ".", ".."].contains(&text.as_str()) {
            return Err(format!("“{text}” can't be the {name}"));
        }
        let encoded = utf8_percent_encode(&text, NON_ALPHANUMERIC).to_string();
        path = path.replace(&format!("{{{name}}}"), &encoded);
        fields.remove(name);
    }
    if !is_in_the_query::<E>() {
        let body = serde_json::to_vec(&fields).map_err(|error| error.to_string())?;
        return Ok(Written {
            path,
            body: Some(body),
        });
    }
    fields.retain(|_, value| !value.is_null());
    let query = serde_urlencoded::to_string(&fields).map_err(|error| error.to_string())?;
    if !query.is_empty() {
        path = format!("{path}?{query}");
    }
    Ok(Written { path, body: None })
}

pub fn read<E: Endpoint>(
    in_path: &[(String, String)],
    query: &str,
    body: &[u8],
) -> Result<E, String> {
    if is_in_the_query::<E>() {
        let query: Vec<(String, String)> =
            serde_urlencoded::from_str(query).map_err(|error| error.to_string())?;
        let is_in_path = |name: &String| in_path.iter().any(|(it, _)| it == name);
        let beside = query.iter().filter(|(name, _)| !is_in_path(name));
        let all: Vec<_> = in_path.iter().chain(beside).collect();
        let all = serde_urlencoded::to_string(all).map_err(|error| error.to_string())?;
        return serde_urlencoded::from_str(&all).map_err(|error| error.to_string());
    }
    let mut fields: Map<String, Value> = match body.trim_ascii() {
        [] => Map::new(),
        body => serde_json::from_slice(body).map_err(|error| without_what_was_sent(&error))?,
    };
    for (name, text) in in_path {
        let value = E::read_in_path(name, text).map_err(|error| format!("{name}: {error}"))?;
        fields.insert(name.clone(), value);
    }
    serde_json::from_value(Value::Object(fields)).map_err(|error| without_what_was_sent(&error))
}

fn without_what_was_sent(error: &serde_json::Error) -> String {
    let said = error.to_string();
    let Some((before, expected)) = said.rsplit_once(", expected ") else {
        return said;
    };
    let what = before.split(['"', '`']).next().unwrap_or_default();
    format!("{}, expected {expected}", what.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::ThreadId;
    use serde::Deserialize;
    use serde_json::json;

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct SetSecret {
        thread: ThreadId,
        name: String,
        value: String,
        #[serde(default)]
        until: Option<u64>,
    }

    endpoint!(SetSecret: PUT "/v2/threads/{thread}/secrets/{name}" (thread, name), Admin => () {
        const MOST: usize = 4;
    });

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Find {
        name: String,
        words: String,
        most: u32,
        is_new: bool,
        #[serde(default)]
        after: Option<u64>,
    }

    endpoint!(Find: GET "/v2/found/{name}" (name), Read => Vec<String>);

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Leave {}

    endpoint!(Leave: POST "/v2/leave" (), Member => ());

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct SendBackup {
        name: String,
        at: u64,
    }

    endpoint!(SendBackup: PUT "/v2/backups/{name}" (name), Ticket => () {
        const SENDS_A_FILE: bool = true;
    });

    const NAMES: [&str; 6] = ["a b", "a/b", "a%2Fb", "{thread}", "é?#&=+", "..a"];

    fn secret(name: &str) -> SetSecret {
        SetSecret {
            thread: ThreadId::made_at(1),
            name: name.into(),
            value: "its value".into(),
            until: None,
        }
    }

    fn found(name: &str) -> Find {
        Find {
            name: name.into(),
            words: "some & more".into(),
            most: 5,
            is_new: true,
            after: None,
        }
    }

    fn as_the_gateway_reads<E: Endpoint>(asked: &E) -> Result<E, String> {
        let Written { path, body } = write(asked).unwrap();
        let url = reqwest::Url::parse(&format!("https://gateway{path}")).unwrap();
        let segments: Vec<_> = url.path().split('/').collect();
        let template: Vec<_> = E::PATH.split('/').collect();
        assert_eq!(segments.len(), template.len(), "{path}");
        let in_path = template.iter().zip(segments).filter_map(|(name, text)| {
            let name = name.strip_prefix('{')?.strip_suffix('}')?;
            let text = percent_encoding::percent_decode_str(text);
            Some((name.to_owned(), text.decode_utf8().unwrap().into_owned()))
        });
        let in_path: Vec<_> = in_path.collect();
        read(
            &in_path,
            url.query().unwrap_or_default(),
            &body.unwrap_or_default(),
        )
    }

    #[test]
    fn whats_written_is_read_whatever_a_name_has() {
        for name in NAMES {
            let asked = secret(name);
            assert_eq!(as_the_gateway_reads(&asked).unwrap(), asked);
            assert_eq!(as_the_gateway_reads(&found(name)).unwrap(), found(name));
        }
        assert_eq!(as_the_gateway_reads(&Leave {}).unwrap(), Leave {});
        let after = Some(7);
        let asked = Find {
            after,
            ..found("a")
        };
        assert_eq!(as_the_gateway_reads(&asked).unwrap(), asked);
    }

    #[test]
    fn beside_a_file_the_rest_is_in_the_query() {
        let asked = SendBackup {
            name: "a b".into(),
            at: 7,
        };
        let written = write(&asked).unwrap();
        assert_eq!(written.path, "/v2/backups/a%20b?at=7");
        assert_eq!(written.body, None);
        let path = [("name".to_owned(), "a b".to_owned())];
        assert_eq!(read::<SendBackup>(&path, "at=7", b"a file"), Ok(asked));
    }

    #[test]
    fn a_name_that_would_lead_elsewhere_isnt_sent() {
        for name in ["", ".", ".."] {
            assert!(write(&secret(name)).is_err(), "{name:?}");
        }
    }

    #[test]
    fn whats_in_the_path_isnt_said_twice_and_wins() {
        let written = write(&secret("TOKEN")).unwrap();
        let body: Value = serde_json::from_slice(&written.body.unwrap()).unwrap();
        assert_eq!(body, json!({"value": "its value", "until": null}));
        let written = write(&found("one")).unwrap();
        let (path, query) = written.path.split_once('?').unwrap();
        let mut query: Vec<_> = query.split('&').collect();
        query.sort();
        assert_eq!((path, written.body), ("/v2/found/one", None));
        assert_eq!(query, ["is_new=true", "most=5", "words=some+%26+more"]);

        let thread = ThreadId::made_at(1);
        let path = [
            ("thread".to_owned(), thread.to_string()),
            ("name".to_owned(), "TOKEN".to_owned()),
        ];
        let body = json!({"name": "OTHER", "value": "x", "thread": 5});
        let read_it: SetSecret = read(&path, "name=THIRD", body.to_string().as_bytes()).unwrap();
        assert_eq!((read_it.thread, read_it.name.as_str()), (thread, "TOKEN"));
        let path = [("name".to_owned(), "one".to_owned())];
        let query = "name=two&words=x&most=1&is_new=false";
        assert_eq!(read::<Find>(&path, query, b"").unwrap().name, "one");
    }

    #[test]
    fn a_value_that_cant_be_read_isnt_repeated() {
        let path = [("name".to_owned(), "TOKEN".to_owned())];
        let thread = ThreadId::made_at(1).to_string();
        for body in [
            json!({"thread": thread, "value": {"hush": "hush, expected \" hush"}}),
            json!({"thread": thread, "value": "x", "until": "hush, expected \" hush"}),
            json!("hush"),
        ] {
            let why = read::<SetSecret>(&path, "", body.to_string().as_bytes()).unwrap_err();
            assert!(
                !why.contains("hush") && why.contains(", expected "),
                "{why}"
            );
        }
    }

    #[test]
    fn what_cant_be_read_says_why() {
        let path = |thread: &str| {
            [
                ("thread".to_owned(), thread.to_owned()),
                ("name".to_owned(), "a".to_owned()),
            ]
        };
        let why = read::<SetSecret>(&path("x"), "", b"{}").unwrap_err();
        assert!(why.starts_with("thread: "), "{why}");
        let its = path(&ThreadId::made_at(1).to_string());
        assert!(read::<SetSecret>(&its, "", b"").is_err());
        assert!(read::<SetSecret>(&its, "", b"[]").is_err());
        let one = [("name".to_owned(), "a".to_owned())];
        let why = read::<Find>(&one, "words=x&most=many&is_new=true", b"");
        assert!(why.is_err());
    }

    #[test]
    fn a_path_has_the_fields_it_says_in_order() {
        assert!(fits("/v2/a", &[]));
        assert!(fits("/v2/a/{one}/b/{two}", &["one", "two"]));
        for (path, fields) in [
            ("/v1/a", &[][..]),
            ("/v2", &[]),
            ("/v2/a/{one}", &[]),
            ("/v2/a", &["one"]),
            ("/v2/a/{one}", &["two"]),
            ("/v2/a/{one}", &["on"]),
            ("/v2/a/{on}", &["one"]),
            ("/v2/a/{one}/{two}", &["two", "one"]),
            ("/v2/a/{one", &["one"]),
            ("/v2/a/one}", &[]),
            ("/v2/a/x{one}", &["one"]),
            ("/v2/a/{one}x", &["one"]),
            ("/v2/a/{*one}", &["one"]),
        ] {
            assert!(!fits(path, fields), "{path} {fields:?}");
        }
    }

    #[test]
    fn each_says_what_it_needs_and_the_usual_size_is_small() {
        assert_eq!((SetSecret::SCOPE, SetSecret::MOST), (Scope::Admin, 4));
        assert_eq!((Find::SCOPE, Find::MOST), (Scope::Read, USUAL_MOST));
        assert_eq!((Leave::NAME, Leave::MEANS), ("Leave", Means::Done));
        assert!(Leave {}.before_v2().is_none());
    }
}
