use super::chrome::{Chrome, DRAWS_WITHIN, IS_DRAWN, LOOK, answers, installed, within_chrome};
use crate::problem;
use meh_link::{
    api::views::PageFiles,
    document::{Starts, Style},
};
use meh_proto::{
    extension::{Reported, Sampled, shortened},
    ui::in_html::{Leads, NO_ACTIONS, NO_THREADS, NOT_OURS, Theme, ViewHears, ViewSays},
};
use serde::Deserialize as _;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

const BEFORE: &str = include_str!("../../../../meh-pages/view.html");
const AROUND_IT: &str = include_str!("sampled.html");
const HOST: &str = "http://frame.meh.localhost/";
const ITS_ADDRESS: &str = "http://page.meh.localhost/";
const NO_CHROME: &str = "There are no pictures, and nothing was tapped: this device has no Chrome.";
const NEVER_QUIET: &str = "it went on asking for more";
const QUIET_AFTER: u8 = 2;
const MOST_ROUNDS: u8 = 60;
const LONGEST: usize = 300;
const LOOKS: [Look; 2] = [
    Look {
        size: (390, 700),
        theme: Theme::Dark,
    },
    Look {
        size: (1100, 720),
        theme: Theme::Light,
    },
];
const FINDS: &str = r#"(name) => {
  const all = document.querySelectorAll("a, button, summary, input, select, textarea, label, [role], [tabindex]");
  const named = (it) => (it.getAttribute("aria-label") ?? (it.innerText || it.value || it.title || "")).trim().replace(/\s+/g, " ");
  const there = [...all].filter((it) => it.checkVisibility()).map((it) => ({ it, name: named(it) }));
  const found = there.find((its) => its.name === name) ?? there.find((its) => its.name.startsWith(name));
  if (!found) return { names: [...new Set(there.map((its) => its.name).filter(Boolean))].slice(0, 20) };
  found.it.scrollIntoView({ block: "nearest", inline: "nearest" });
  const { left, right, top, bottom } = found.it.getBoundingClientRect();
  const middle = (from, to, size) => (Math.max(from, 0) + Math.min(to, size)) / 2;
  const isSeen = right > 0 && bottom > 0 && left < innerWidth && top < innerHeight;
  return isSeen ? { at: [middle(left, right, innerWidth), middle(top, bottom, innerHeight)] } : { outside: true };
}"#;

struct Look {
    size: (u32, u32),
    theme: Theme,
}

impl Look {
    fn is_dark(&self) -> bool {
        self.theme == Theme::Dark
    }

    fn name(&self) -> &'static str {
        match self.theme {
            Theme::Dark => "dark",
            Theme::Light => "light",
        }
    }

    fn style(&self) -> Style {
        Style::deserialize(&LOOK["styles"][self.name()]).unwrap_or_default()
    }
}

#[derive(Debug, Default)]
struct Seen {
    pictures: Vec<String>,
    did: Vec<String>,
    missing: Vec<String>,
    said: Vec<String>,
}

pub struct Pictured {
    pub report: Reported,
    pub pictures: Vec<String>,
}

pub async fn pictures(page: &Sampled) -> Pictured {
    let what = format!("Its {}, in pictures", page.of);
    let (says, pictures) = match installed().await {
        None => (Ok(NO_CHROME.to_owned()), vec![]),
        Some(program) => match drawn_by(&program, page).await {
            Err(why) => (Err(why.to_string()), vec![]),
            Ok(mut seen) => (seen.in_words(), std::mem::take(&mut seen.pictures)),
        },
    };
    Pictured {
        report: Reported::found(&what, says),
        pictures,
    }
}

async fn drawn_by(program: &Path, page: &Sampled) -> problem::Result<Seen> {
    let draws = async |chrome: &mut Chrome| {
        let mut seen = Seen::default();
        for look in &LOOKS {
            let mut drawing = Drawing {
                page,
                chrome,
                world: Value::Null,
                did: vec![],
                missing: vec![],
            };
            let picture = drawing.draws(look).await?;
            seen.pictures.push(picture);
            for (all, more) in [
                (&mut seen.did, drawing.did),
                (&mut seen.missing, drawing.missing),
            ] {
                let new: Vec<_> = more.into_iter().filter(|it| !all.contains(it)).collect();
                all.extend(new);
            }
        }
        seen.said = std::mem::take(&mut chrome.said);
        Ok(seen)
    };
    within_chrome(program, DRAWS_WITHIN, draws).await
}

impl Seen {
    fn in_words(&self) -> Result<String, String> {
        let sizes = LOOKS.map(|its| format!("{}px wide and {}", its.size.0, its.name()));
        let mut lines = vec![format!("It's {}.", sizes.join(", then "))];
        lines.extend(self.did.iter().cloned());
        lines.extend(self.missing.iter().cloned());
        if !self.said.is_empty() {
            lines.push("Its console:".to_owned());
            lines.extend(self.said.iter().map(|said| format!("- {said}")));
        }
        let is_wrong = self.said.iter().any(|its| its.starts_with("error: "));
        let lines = lines.join("\n");
        match is_wrong || !self.missing.is_empty() {
            true => Err(lines),
            false => Ok(lines),
        }
    }
}

struct Drawing<'a> {
    page: &'a Sampled,
    chrome: &'a mut Chrome,
    world: Value,
    did: Vec<String>,
    missing: Vec<String>,
}

fn written(value: &Value) -> String {
    shortened(&value.to_string(), LONGEST)
}

impl Drawing<'_> {
    async fn draws(&mut self, look: &Look) -> Result<String, String> {
        let files = PageFiles {
            html: self.page.html.clone(),
            code: self.page.code.clone(),
        };
        let document = files.document(&Starts {
            before: BEFORE,
            theme: look.theme,
            style: &look.style(),
            kept: None,
        });
        let pages = BTreeMap::from([
            (HOST.to_owned(), answers("", AROUND_IT)),
            (
                ITS_ADDRESS.to_owned(),
                answers(&document.policy, &document.html),
            ),
        ]);
        let sized = (look.size, look.is_dark());
        let target = self.chrome.opens(HOST, pages, sized).await?;
        self.chrome.waits_for = "its first frame";
        let tree = self.chrome.ask("Page.getFrameTree", json!({})).await?;
        let frame = &tree["frameTree"]["childFrames"][0]["frame"]["id"];
        let world = json!({"frameId": frame, "worldName": "meh"});
        let mut world = self.chrome.ask("Page.createIsolatedWorld", world).await?;
        self.world = world["executionContextId"].take();
        while self.asks_around("!!port").await? != true {}
        self.tells(&ViewHears::Draws {
            at: None,
            data: self.page.data.clone(),
            threads: self.page.threads.clone(),
        })
        .await?;
        self.settles().await?;
        for name in &self.page.taps {
            self.taps(name).await?;
        }
        self.chrome.waits_for = "its picture";
        let (width, height) = look.size;
        let picture = self.chrome.pictures((0, width, height)).await?;
        let closes = json!({"targetId": target});
        self.chrome.ask("Target.closeTarget", closes).await?;
        Ok(picture)
    }

    async fn tells(&mut self, it: &ViewHears) -> Result<(), String> {
        let told = json!(json!(it).to_string());
        self.chrome
            .evaluate_in(None, &format!("hears({told})"))
            .await?;
        Ok(())
    }

    async fn asks_around(&mut self, script: &str) -> Result<Value, String> {
        self.chrome.evaluate_in(Some(&self.world), IS_DRAWN).await?;
        self.chrome.evaluate_in(None, script).await
    }

    async fn settles(&mut self) -> Result<(), String> {
        let mut quiet = 0;
        for _ in 0..MOST_ROUNDS {
            let took = self.asks_around("said.splice(0)").await?;
            let said = took.as_array().into_iter().flatten();
            let mut has_asked = false;
            for said in said.filter_map(Value::as_str) {
                has_asked |= self.hears(said).await?;
            }
            quiet = if has_asked { 0 } else { quiet + 1 };
            if quiet >= QUIET_AFTER {
                return Ok(());
            }
        }
        Err(NEVER_QUIET.to_owned())
    }

    async fn hears(&mut self, said: &str) -> Result<bool, String> {
        let (id, answer) = match ViewSays::read(said) {
            Err(why) => match ViewSays::id_of(said) {
                Some(id) => (id, Err(why)),
                None => return Ok(false),
            },
            Ok(ViewSays::Open { id, leads }) => {
                self.did.push(match leads {
                    Leads::At { at, .. } => format!("It opened {}.", written(&at)),
                    Leads::Thread { thread } => format!("It opened the thread {thread}."),
                    Leads::Link { link } => format!("It opened {link}."),
                });
                (id, Ok(None))
            }
            Ok(ViewSays::Act {
                id,
                does,
                about,
                confirm,
            }) => {
                if self.page.of == "panel" {
                    let about = about.map(|its| format!(" about {}", written(&its)));
                    let asked = confirm.map(|its| format!(", once {its:?} is confirmed"));
                    let (about, asked) = (about.unwrap_or_default(), asked.unwrap_or_default());
                    self.did.push(format!("It ran {does}{about}{asked}."));
                    (id, Ok(Some(json!({"did": "done"}))))
                } else {
                    (id, Err(NO_ACTIONS.to_owned()))
                }
            }
            Ok(ViewSays::Details { id, thread }) => (id, self.details(&thread).map(Some)),
            Ok(_) => return Ok(false),
        };
        self.tells(&match answer {
            Ok(result) => ViewHears::Answers { id, result },
            Err(why) => ViewHears::Fails { id, why },
        })
        .await?;
        Ok(true)
    }

    fn details(&self, thread: &str) -> Result<Value, String> {
        let threads = self.page.threads.as_ref().ok_or(NO_THREADS)?;
        let mut items = threads["items"].as_array().into_iter().flatten();
        if !items.any(|its| its["thread"] == thread) {
            return Err(NOT_OURS.to_owned());
        }
        let known = self.page.details.get(thread).cloned();
        Ok(known.unwrap_or_else(|| json!({"thread": thread, "plan": [], "parts": []})))
    }

    async fn taps(&mut self, name: &str) -> Result<(), String> {
        self.chrome.waits_for = "what a tap does";
        let finds = format!("({FINDS})({})", json!(name));
        let found = self.chrome.evaluate_in(Some(&self.world), &finds).await?;
        if found["outside"] == true {
            self.missing
                .push(format!("{name:?} is outside of what's seen"));
            return Ok(());
        }
        if !found["at"].is_array() {
            let there = written(&found["names"]);
            self.missing
                .push(format!("There's no {name:?} to tap, only {there}"));
            return Ok(());
        }
        for kind in ["mousePressed", "mouseReleased"] {
            let presses = json!({"type": kind, "x": found["at"][0], "y": found["at"][1],
                "button": "left", "clickCount": 1});
            self.chrome.ask("Input.dispatchMouseEvent", presses).await?;
        }
        self.settles().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use meh_extensions::{Checked, checks};
    use meh_proto::extension::{InHtml, Package};
    use meh_testing::{Need, needs};

    const ID: &str = "00000000020000000000000002";

    fn page(html: &str, code: &str, taps: &[&str]) -> Sampled {
        Sampled {
            of: "panel".to_owned(),
            html: html.into(),
            code: code.into(),
            data: json!({"text": "Cart page"}),
            threads: Some(json!({"items": [{"thread": ID, "title": "Cart page"}], "omitted": 0})),
            details: json!({ID: {"thread": ID, "plan": [], "parts": [], "asked": "Fix it"}})
                .as_object()
                .cloned()
                .unwrap(),
            taps: taps.iter().map(|its| (*its).to_owned()).collect(),
        }
    }

    async fn seen(page: &Sampled) -> Seen {
        let program = installed().await;
        needs(Need::Chrome(program.as_deref()));
        drawn_by(&program.unwrap(), page).await.unwrap()
    }

    fn colour_at(picture: &str, (x, y): (u32, u32)) -> [u8; 3] {
        let picture = STANDARD.decode(picture).unwrap();
        let picture = image::load_from_memory(&picture).unwrap().to_rgb8();
        picture.get_pixel(x, y).0
    }

    #[tokio::test]
    async fn a_page_is_drawn_twice_and_says_what_a_tap_did() {
        let html = "<style>body { background: rgb(1, 2, 3) } button { display: block }</style><main></main>";
        let code = "
            const button = (text, does) => {
              const it = Object.assign(document.createElement('button'), { textContent: text, onclick: does });
              document.querySelector('main').append(it);
            };
            meh.draws(({ data, threads }) => {
              document.querySelector('main').replaceChildren();
              button(data.text, async () => {
                const { asked } = await meh.details(threads.items[0].thread);
                button(asked, async () => {
                  const { did } = await meh.act('asks', { about: 'it', confirm: 'Ask it?' });
                  if (did === 'done') document.body.style.background = 'rgb(7, 8, 9)';
                });
                button('Back', () => meh.open({ at: null }));
              });
            });";
        let mut its = seen(&page(html, code, &["Cart", "Back", "Fix it", "Nobody"])).await;
        assert_eq!(its.pictures.len(), 2);
        for picture in &its.pictures {
            assert_eq!(colour_at(picture, (380, 690)), [7, 8, 9]);
        }
        let did = [
            "It opened null.",
            "It ran asks about \"it\", once \"Ask it?\" is confirmed.",
        ];
        assert_eq!(its.did, did);
        let missing = "There's no \"Nobody\" to tap, only [\"Cart page\",\"Fix it\",\"Back\"]";
        assert_eq!(its.missing, [missing]);
        assert_eq!(its.said, Vec::<String>::new());
        assert!(its.in_words().unwrap_err().contains(missing));
        its.missing.clear();
        let words = "It's 390px wide and dark, then 1100px wide and light.\n";
        assert!(its.in_words().unwrap().starts_with(words));
    }

    #[tokio::test]
    async fn what_a_page_may_not_do_is_in_its_console() {
        let code = "
            meh.open({ thread: 'a' }).catch(() => {});
            meh.details('another').catch(() => {});
            fetch('https://example.com/').catch(() => {});
            missing();";
        let its = seen(&page("", code, &[])).await;
        assert_eq!(its.did, Vec::<String>::new());
        let said = its.in_words().unwrap_err();
        for part in [
            "It needs a tap",
            NOT_OURS,
            "example.com",
            "missing is not defined",
        ] {
            assert!(said.contains(part), "{part} isn't in {said}");
        }
    }

    #[tokio::test]
    async fn only_a_panel_has_actions() {
        let code = "meh.draws(() => {
              const it = Object.assign(document.createElement('button'), { textContent: 'Ask' });
              it.onclick = () => meh.act('asks').catch(() => {});
              document.body.replaceChildren(it);
            });";
        let page = Sampled {
            of: "page".to_owned(),
            ..page("", code, &["Ask"])
        };
        let its = seen(&page).await;
        assert_eq!((its.did.len(), its.said.len()), (0, 1), "{:?}", its.said);
        assert!(its.said[0].contains(NO_ACTIONS), "{:?}", its.said);
    }

    async fn drawn_as_sampled(name: &str, package: &Package, test: &str) {
        let Checked { report, pages } = checks(package, Ok(Some(test.to_owned())));
        assert!(report.iter().all(|its| its.is_fine), "{name}: {report:?}");
        assert!(!pages.is_empty(), "{name} draws no page");
        for page in &pages {
            let its = seen(page).await;
            let says = its.in_words().unwrap();
            assert_eq!(
                says, "It's 390px wide and dark, then 1100px wide and light.",
                "{name}"
            );
            let Ok(folder) = std::env::var("MEH_PICTURES") else {
                continue;
            };
            for (picture, look) in its.pictures.iter().zip(&LOOKS) {
                let picture = STANDARD.decode(picture).unwrap();
                let to = format!("{folder}/{name}-{}-{}.png", page.of, look.name());
                std::fs::write(to, picture).unwrap();
            }
        }
    }

    macro_rules! example {
        ($name:literal) => {{
            const VIEW: &str = include_str!(concat!(
                "../../../../meh-extensions/examples/",
                $name,
                "/tools.meh/view.html"
            ));
            const VIEW_CODE: &str = include_str!(concat!(
                "../../../../meh-extensions/examples/",
                $name,
                "/tools.meh/view.ts"
            ));
            const MANIFEST: &str = include_str!(concat!(
                "../../../../meh-extensions/examples/",
                $name,
                "/plugin.json"
            ));
            const CODE: &str = include_str!(concat!(
                "../../../../meh-extensions/examples/",
                $name,
                "/tools.meh/main.ts"
            ));
            const TEST: &str = include_str!(concat!(
                "../../../../meh-extensions/examples/",
                $name,
                "/test/main.ts"
            ));
            let view = InHtml {
                html: VIEW.into(),
                code: VIEW_CODE.into(),
            };
            let package = Package {
                view: Some(view),
                ..Package::new(MANIFEST, CODE)
            };
            drawn_as_sampled($name, &package, TEST).await;
        }};
    }

    #[tokio::test]
    async fn the_example_is_drawn_with_the_work_its_sample_has() {
        example!("progress");
    }

    #[tokio::test]
    async fn an_accounts_page_is_drawn_with_what_its_service_answers() {
        example!("hours");
    }

    #[tokio::test]
    async fn graph_is_drawn_with_the_work_its_samples_have() {
        let test = include_str!("../../../../../extensions/graph/test/main.ts");
        drawn_as_sampled("graph", &meh_bundle::package("graph"), test).await;
    }

    #[test]
    fn each_look_has_the_styles_of_the_app() {
        for look in &LOOKS {
            let style = look.style();
            assert!(style.contains_key("--meh-background"), "{style:?}");
        }
    }
}
