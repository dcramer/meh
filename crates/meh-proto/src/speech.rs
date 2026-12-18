use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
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
        let orders = [Order::Start, Order::Stop].map(|it| serde_json::to_string(&it).unwrap());
        assert_eq!(orders, [r#""start""#, r#""stop""#]);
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
