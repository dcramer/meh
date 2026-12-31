use super::{
    execute::{CarriedOut, carry_out},
    repository_look::{LookForRepository, install},
    skills_finder, vocabulary,
};
use crate::{
    Gateway, GatewayError, Result, Step, View,
    components::{
        connectors::{self, AddServer},
        extensions::{InstallExtension, InstallOffered},
        skills::AddSkills,
    },
    shared::{
        access::Caller,
        permissions::{
            Approved, AskedBy, GuardedAction, Leads, Look, Moot, Prompt, StoredRequest, approve,
            is_answered, question,
        },
    },
    workflows::{
        automations::{CreateAutomationAction, UpdateAutomationAction},
        extension_tools::ExtensionToolAction,
    },
};
use meh_link::{
    api::{
        Scope,
        permissions::{ApprovePermission, PermissionQuestion, PermissionState},
    },
    rpc::RpcError,
    text_sanitize,
};
use meh_proto::id::PermissionId;
use serde::{
    Deserialize, Deserializer,
    de::{DeserializeOwned, Error, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Value};
use std::{collections::BTreeSet, fmt, pin::Pin, sync::LazyLock};

const LONGEST: usize = 16 * 1024;
const UNSEEN: &str = "a value has characters that can't be seen";

pub type Running<T> = Pin<Box<dyn Future<Output = T> + Send>>;
type Finds = Box<dyn Fn(Look, AskedBy, Value) -> Running<Result<Leads>> + Send + Sync>;

pub struct ActionKind {
    pub name: &'static str,
    pub scopes: &'static [Scope],
    pub reads: fn(&Value) -> bool,
    pub prompt: fn(&Value, &View) -> Result<std::result::Result<Prompt, Moot>>,
    pub is_answered: fn(&mut Step, &StoredRequest, &BTreeSet<String>) -> Result<()>,
    pub question:
        fn(&View, &StoredRequest) -> Result<std::result::Result<PermissionQuestion, Moot>>,
    pub approve: fn(&View, &Caller, &StoredRequest, &ApprovePermission) -> Result<Approved>,
    pub carry_out: fn(Gateway, PermissionId) -> Running<Result<CarriedOut>>,
}

pub struct Change {
    pub name: &'static str,
    pub about: &'static str,
    pub values: &'static [(&'static str, &'static str)],
    allows_spaces: bool,
    allows_subthreads: bool,
    kinds: Vec<ActionKind>,
    finds: Finds,
}

fn unreadable(error: &serde_json::Error) -> GatewayError {
    RpcError::from(format!("those values can't be used: {error}")).into()
}

impl ActionKind {
    fn of<A: GuardedAction>() -> Self {
        Self {
            name: A::NAME,
            scopes: A::SCOPES,
            reads: |values| serde_json::from_value::<A>(values.clone()).is_ok(),
            prompt: |values, view| {
                let action = serde_json::from_value::<A>(values.clone());
                action.map_err(|error| unreadable(&error))?.prompt(view)
            },
            is_answered: is_answered::<A>,
            question: question::<A>,
            approve: approve::<A>,
            carry_out: |gateway, id| Box::pin(carry_out::<A>(gateway, id)),
        }
    }
}

impl Change {
    pub fn new<A, W, F>(
        (name, about): (&'static str, &'static str),
        values: &'static [(&'static str, &'static str)],
        finds: impl Fn(Look, AskedBy, W) -> F + Send + Sync + 'static,
    ) -> Self
    where
        A: GuardedAction,
        W: DeserializeOwned,
        F: Future<Output = Result<Leads>> + Send + 'static,
    {
        let finds = move |look, by, with| -> Running<Result<Leads>> {
            match serde_json::from_value::<W>(with) {
                Ok(with) => Box::pin(finds(look, by, with)),
                Err(error) => Box::pin(async move { Err(unreadable(&error)) }),
            }
        };
        Self {
            name,
            about,
            values,
            allows_spaces: false,
            allows_subthreads: false,
            kinds: vec![ActionKind::of::<A>()],
            finds: Box::new(finds),
        }
    }

    pub fn direct<W, F>(
        (name, about): (&'static str, &'static str),
        values: &'static [(&'static str, &'static str)],
        finds: impl Fn(Look, AskedBy, W) -> F + Send + Sync + 'static,
    ) -> Self
    where
        W: DeserializeOwned,
        F: Future<Output = Result<Leads>> + Send + 'static,
    {
        let finds = move |look, by, with| -> Running<Result<Leads>> {
            match serde_json::from_value::<W>(with) {
                Ok(with) => Box::pin(finds(look, by, with)),
                Err(error) => Box::pin(async move { Err(unreadable(&error)) }),
            }
        };
        Self {
            name,
            about,
            values,
            allows_spaces: true,
            allows_subthreads: true,
            kinds: vec![],
            finds: Box::new(finds),
        }
    }

    pub fn allows_spaces(&self) -> bool {
        self.allows_spaces
    }

    pub fn allows_subthreads(&self) -> bool {
        self.allows_subthreads
    }

    #[cfg(test)]
    pub fn is_direct(&self) -> bool {
        self.kinds.is_empty()
    }

    pub fn or<A: GuardedAction>(mut self) -> Self {
        self.kinds.push(ActionKind::of::<A>());
        self
    }

    pub async fn leads(&self, look: Look, by: AskedBy, with: Value) -> Result<Leads> {
        let leads = (self.finds)(look, by, read_strictly(with)?).await?;
        if let Leads::Asks(action) = &leads
            && !self.kinds.iter().any(|kind| kind.name == action.name())
        {
            return Err(RpcError::from("that change leads to something else").into());
        }
        Ok(leads)
    }
}

fn all() -> Vec<Change> {
    let ours = vec![
        Change::new::<InstallExtension, _, _>(
            ("extension_install", "Install, replace or update one"),
            &[
                ("extension", "Its name, if you know it"),
                (
                    "repository",
                    "Where it's from, such as acme/tools, if it isn't listed here",
                ),
            ],
            install,
        )
        .or::<InstallOffered>()
        .or::<LookForRepository>(),
        Change::new::<AddServer, _, _>(
            (
                "connector_add",
                "Add one to this project. It takes a sign-in or key only from the person, later",
            ),
            &[
                ("name", "One that's offered here, such as Linear"),
                (
                    "address",
                    "Its https address, if it isn't offered here. Never one with a key in it",
                ),
            ],
            connectors::add,
        ),
        Change::new::<AddSkills, _, _>(
        (
            "skills_add",
            "Turn on skills that are off, also from a repository that isn't listed here",
        ),
        &[
            (
                "from",
                "A repository such as acme/skills, or a connector of this project. Not needed if only one place has a \
                 skill of that name",
            ),
            (
                "skills",
                "A list of up to 20 names. Without it, all that are off",
            ),
        ],
        skills_finder::add,
    )
        .or::<LookForRepository>(),
        Change::direct(
            (
                "words_set",
                "Add or remove speech-to-text words and heard_as overrides across all devices. Applies immediately without asking",
            ),
            &[
                (
                    "add",
                    "List of { word, heard_as?: [string] } entries to add (words up to 60 chars, 200 words max, 20 overrides per word)",
                ),
                ("remove_words", "List of words to remove"),
                (
                    "remove_heard_as",
                    "List of { word, heard_as: [string] } overrides to remove",
                ),
            ],
            vocabulary::set,
        ),
    ];
    #[cfg(any(test, feature = "test"))]
    let ours = ours.into_iter().chain(super::tests::changes()).collect();
    ours
}

pub static CHANGES: LazyLock<Vec<Change>> = LazyLock::new(all);

static INTERNAL_ACTIONS: LazyLock<Vec<ActionKind>> = LazyLock::new(|| {
    vec![
        ActionKind::of::<CreateAutomationAction>(),
        ActionKind::of::<UpdateAutomationAction>(),
        ActionKind::of::<ExtensionToolAction>(),
    ]
});

pub fn change_called(name: &str) -> Option<&'static Change> {
    CHANGES.iter().find(|its| its.name == name)
}

pub fn action_called(name: &str) -> Option<&'static ActionKind> {
    let mut kinds = CHANGES
        .iter()
        .flat_map(|its| &its.kinds)
        .chain(INTERNAL_ACTIONS.iter());
    kinds.find(|kind| kind.name == name)
}

pub fn handler_of(request: &StoredRequest) -> Option<&'static ActionKind> {
    let is_readable = request.state() != PermissionState::Unknown;
    let kind = action_called(request.action()).filter(|_| is_readable);
    kind.filter(|its| (its.reads)(request.values()))
}

pub fn is_unreadable(request: &StoredRequest) -> bool {
    request.outcome().is_none() && handler_of(request).is_none()
}

fn read_strictly(with: Value) -> Result<Value> {
    let with = match with {
        Value::String(text) if text.len() <= LONGEST => {
            let read = serde_json::from_str::<WithoutRepeats>(&text);
            read.map_err(|error| unreadable(&error))?.0
        }
        Value::Null => Value::Object(Map::new()),
        its => its,
    };
    if with.to_string().len() > LONGEST {
        return Err(RpcError::from("those values are too long").into());
    }
    match has_unseen(&with) {
        true => Err(RpcError::from(UNSEEN).into()),
        false => Ok(with),
    }
}

fn has_unseen(value: &Value) -> bool {
    match value {
        Value::String(text) => text_sanitize::has_unseen(text),
        Value::Array(all) => all.iter().any(has_unseen),
        Value::Object(all) => all
            .iter()
            .any(|(name, value)| text_sanitize::has_unseen(name) || has_unseen(value)),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

struct WithoutRepeats(Value);

impl<'de> Deserialize<'de> for WithoutRepeats {
    fn deserialize<D: Deserializer<'de>>(from: D) -> std::result::Result<Self, D::Error> {
        from.deserialize_any(Reads).map(Self)
    }
}

struct Reads;

impl<'de> Visitor<'de> for Reads {
    type Value = Value;

    fn expecting(&self, to: &mut fmt::Formatter) -> fmt::Result {
        to.write_str("JSON")
    }

    fn visit_bool<E: Error>(self, its: bool) -> std::result::Result<Value, E> {
        Ok(its.into())
    }

    fn visit_i64<E: Error>(self, its: i64) -> std::result::Result<Value, E> {
        Ok(its.into())
    }

    fn visit_u64<E: Error>(self, its: u64) -> std::result::Result<Value, E> {
        Ok(its.into())
    }

    fn visit_f64<E: Error>(self, its: f64) -> std::result::Result<Value, E> {
        Ok(its.into())
    }

    fn visit_str<E: Error>(self, its: &str) -> std::result::Result<Value, E> {
        Ok(its.into())
    }

    fn visit_unit<E: Error>(self) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut from: A) -> std::result::Result<Value, A::Error> {
        let mut all = vec![];
        while let Some(WithoutRepeats(its)) = from.next_element()? {
            all.push(its);
        }
        Ok(all.into())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut from: A) -> std::result::Result<Value, A::Error> {
        let mut all = Map::new();
        while let Some((name, WithoutRepeats(its))) = from.next_entry::<String, _>()? {
            if all.contains_key(&name) {
                return Err(A::Error::custom(format!("{name} is there twice")));
            }
            all.insert(name, its);
        }
        Ok(all.into())
    }
}
