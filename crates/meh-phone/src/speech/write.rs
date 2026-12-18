use meh_client::speech::Written;
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Deserialize)]
pub struct Write {
    said: String,
    field: String,
    #[serde(default)]
    written: Option<Written>,
    #[serde(default)]
    selected: Option<Range<usize>>,
}

#[derive(Debug, Serialize)]
pub struct Wrote {
    field: String,
    written: Written,
}

impl Write {
    pub fn down(self) -> Wrote {
        let end = self.field.len();
        let mut written = self.written.unwrap_or_else(|| {
            let selected = self
                .selected
                .filter(|it| self.field.get(it.clone()).is_some());
            Written::over(selected.unwrap_or(end..end), &self.field)
        });
        let edit = written.write(&self.said, &self.field, end);
        Wrote {
            field: edit.apply(&self.field),
            written,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn write(asked: &Value) -> Value {
        let write: Write = serde_json::from_value(asked.clone()).unwrap();
        serde_json::to_value(write.down()).unwrap()
    }

    #[test]
    fn what_you_say_changes_in_place_while_you_talk() {
        let first = write(&json!({
            "said": "look at the", "field": "Hi. Thanks", "selected": {"start": 3, "end": 3},
        }));
        assert_eq!(first["field"], "Hi. look at the Thanks");
        let last = write(&json!({
            "said": "Look at the logs.", "field": first["field"], "written": first["written"],
        }));
        assert_eq!(last["field"], "Hi. Look at the logs. Thanks");
        let taken_back =
            write(&json!({"said": "", "field": last["field"], "written": last["written"]}));
        assert_eq!(taken_back["field"], "Hi. Thanks");
    }

    #[test]
    fn it_goes_at_the_end_when_nobody_knows_where_you_are() {
        let nowhere = write(&json!({"said": "look", "field": "Hi"}));
        assert_eq!(nowhere["field"], "Hi look");
        let inside_a_letter = json!({
            "said": "look", "field": "Hé", "selected": {"start": 2, "end": 2},
        });
        assert_eq!(write(&inside_a_letter)["field"], "Hé look");
    }
}
