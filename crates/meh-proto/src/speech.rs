use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    Hints(Vec<String>),
    Start,
    Stop,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Heard {
    Ready { runs_on: String },
    Level(f32),
    SoFar(String),
    Text(String),
    Failed(Trouble),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trouble {
    NoMicrophone,
    NotAllowed,
    OnlySilence,
    Microphone(String),
    Engine(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_message_is_one_line_of_json() {
        let words = vec!["Cramer".to_owned()];
        let orders = [Order::Hints(words), Order::Start, Order::Stop];
        let orders = orders.map(|it| serde_json::to_string(&it).unwrap());
        assert_eq!(
            orders,
            [r#"{"hints":["Cramer"]}"#, r#""start""#, r#""stop""#]
        );
        let heard = [
            (Heard::Level(0.5), r#"{"level":0.5}"#),
            (Heard::Text("two\nlines".into()), r#"{"text":"two\nlines"}"#),
            (
                Heard::Failed(Trouble::NoMicrophone),
                r#"{"failed":"no_microphone"}"#,
            ),
        ];
        for (heard, line) in heard {
            assert_eq!(serde_json::to_string(&heard).unwrap(), line);
            assert_eq!(serde_json::from_str::<Heard>(line).unwrap(), heard);
        }
    }
}
