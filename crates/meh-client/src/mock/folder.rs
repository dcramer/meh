use super::ThreadLog;
use meh_proto::{
    event::EventKind,
    folder::{Entry, File, Found, Look, Place, Seen},
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const SESSION: &str = "src/auth/session.ts";
const REFRESH: &str = "src/auth/refresh.rs";

const WEB: &[(&str, &str)] = &[
    (
        SESSION,
        r#"@@ -1,6 +1,11 @@
 import { banner } from "./banner";
+import { session } from "./store";
+
+export function remaining(now: number) {
+  return session.expiresAt - now;
+}
 function reconnect() {
-  const time = expiresAt - Date.now();
-  banner.show(time);
+  const time = remaining(Date.now());
+  banner.update(time);
   scheduleCheck(time);
 }"#,
    ),
    (
        "tests/session.test.ts",
        r#"@@ -0,0 +1,8 @@
+import { remaining } from "../src/auth/session";
+import { session } from "../src/auth/store";
+
+test("uses the new expiry after sleep", () => {
+  session.expiresAt = 30;
+  session.expiresAt = 60;
+  expect(remaining(55)).toBe(5);
+});"#,
    ),
];

const API: &[(&str, &str)] = &[
    (
        REFRESH,
        r#"@@ -1,5 +1,9 @@
 impl Session {
     async fn refresh(&self) -> Result<Token> {
-        self.client.refresh().await
+        let mut pending = self.pending.lock().await;
+        let next = pending.get_or_insert_with(|| self.client.refresh().shared());
+        let token = next.clone();
+        drop(pending);
+        token.await
     }
 }"#,
    ),
    (
        "tests/auth_refresh.rs",
        r#"@@ -0,0 +1,7 @@
+#[tokio::test]
+async fn one_refresh() {
+    let session = session();
+    let (first, second) = tokio::join!(session.refresh(), session.refresh());
+    assert_eq!(first, second);
+    assert_eq!(session.calls(), 1);
+}"#,
    ),
];

pub fn see(log: &ThreadLog, look: &Look) -> Seen {
    let files = log.events.iter().find_map(|event| {
        let EventKind::Step(step) = &event.kind else {
            return None;
        };
        match step.subject.as_str() {
            SESSION => Some(WEB),
            REFRESH => Some(API),
            _ => None,
        }
    });
    Seen {
        stamp: "mock".into(),
        found: answer(files.unwrap_or_default(), look).map_or_else(
            || Found::Failed("That file isn't in the folder.".into()),
            Found::Answer,
        ),
    }
}

fn answer(files: &[(&str, &str)], look: &Look) -> Option<Value> {
    let diff = |path: &str| files.iter().find(|(name, _)| *name == path).map(|it| it.1);
    Some(match look {
        Look::Changes => {
            let rows = files.iter().map(|(path, text)| {
                let count = |sign: char| text.lines().filter(|line| line.starts_with(sign)).count();
                json!({"path": path, "added": count('+'), "removed": count('-')})
            });
            json!(rows.collect::<Vec<_>>())
        }
        Look::Diff { path } => json!(diff(path)?),
        Look::List { path } => {
            if diff(path).is_some() {
                return Some(Value::Null);
            }
            let prefix = if path.is_empty() {
                String::new()
            } else {
                format!("{path}/")
            };
            let entries = files.iter().filter_map(|(path, _)| {
                let tail = path.strip_prefix(&prefix)?;
                let (name, folder) = tail
                    .split_once('/')
                    .map_or((tail, false), |(name, _)| (name, true));
                Some(Entry {
                    name: name.to_owned(),
                    folder,
                })
            });
            json!(entries.collect::<BTreeSet<_>>())
        }
        Look::Read { path } => {
            let lines = diff(path)?
                .lines()
                .filter_map(|line| line.strip_prefix([' ', '+']));
            json!(File::Text(lines.collect::<Vec<_>>().join("\n")))
        }
        Look::Find { link } => {
            let path = link.trim_start_matches("./");
            let (path, line) = path
                .split_once("#L")
                .or_else(|| path.split_once(':'))
                .map_or((path, None), |(path, number)| (path, number.parse().ok()));
            diff(path)?;
            json!(Place {
                path: path.to_owned(),
                line,
                saves: None,
            })
        }
        Look::Branch => json!("main"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_files_and_links_open_the_same_text() {
        let see = |look| answer(WEB, &look).expect("in the folder");
        let path = SESSION.to_owned();
        assert_eq!(
            see(Look::Changes)[0],
            json!({"path": path, "added": 7, "removed": 2})
        );
        let list = see(Look::List {
            path: "src/auth".into(),
        });
        assert_eq!(list, json!([{"name":"session.ts","folder":false}]));
        assert_eq!(see(Look::List { path: path.clone() }), Value::Null);
        let link = format!("./{SESSION}:4");
        assert_eq!(see(Look::Find { link }), json!({"path": path, "line": 4}));
        let text = see(Look::Read { path: path.clone() });
        let line = text["text"].as_str().unwrap().lines().nth(3).unwrap();
        assert!(line.contains("function remaining"));
        let diff = see(Look::Diff { path });
        assert!(
            diff.as_str()
                .unwrap()
                .lines()
                .any(|it| it.strip_prefix('+') == Some(line))
        );
    }
}
