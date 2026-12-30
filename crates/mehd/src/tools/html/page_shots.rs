use super::chrome::{Chrome, DRAWS_WITHIN, IS_DRAWN, LOOK, answers, installed, within_chrome};
use crate::cli_error;
use meh_extensions::{PageState, render_sample};
use meh_link::{
    api::views::{ActionResult, PageFiles},
    document::{DocumentOptions, Style},
};
use meh_proto::{
    extension::{Package, Reported, SampledPage, shortened},
    ui::html_page::{
        NO_ACTIONS, NO_THREADS, NO_USER_ACTIVATION, OpenTarget, PageEvent, PageRequest, Platform,
        Theme, UNKNOWN_THREAD, sanitize_prompt,
    },
};
use serde::Deserialize as _;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, sync::Arc};

const HEAD: &str = include_str!("../../../../meh-pages/view.html");
const HOST_HTML: &str = include_str!("page_shots.html");
const HOST_URL: &str = "http://frame.meh.localhost/";
const PAGE_URL: &str = "http://page.meh.localhost/";
const NO_CHROME: &str =
    "There are no pictures, and nothing was clicked: this device has no Chrome.";
const NEVER_IDLE: &str = "it went on asking for more";
const IDLE_AFTER: u8 = 2;
const MAX_ROUNDS: u8 = 60;
const MAX_CHARS: usize = 300;
const VIEWPORTS: [Viewport; 2] = [
    Viewport {
        size: (390, 700),
        theme: Theme::Dark,
    },
    Viewport {
        size: (1100, 720),
        theme: Theme::Light,
    },
];
const FIND_CONTROL: &str = r#"(name) => {
  const all = document.querySelectorAll("a, button, summary, input, select, textarea, label, [role], [tabindex]");
  const named = (it) => (it.getAttribute("aria-label") || it.innerText || it.value || it.title || "").trim().replace(/\s+/g, " ");
  const there = [...all].filter((it) => it.checkVisibility()).map((it) => ({ it, name: named(it) }));
  const found = there.find((its) => its.name === name) ?? there.find((its) => its.name.startsWith(name));
  if (!found) return { names: [...new Set(there.map((its) => its.name).filter(Boolean))].slice(0, 20) };
  found.it.scrollIntoView({ block: "nearest", inline: "nearest" });
  const { left, right, top, bottom } = found.it.getBoundingClientRect();
  const middle = (from, to, size) => (Math.max(from, 0) + Math.min(to, size)) / 2;
  const isSeen = right > 0 && bottom > 0 && left < innerWidth && top < innerHeight;
  return isSeen ? { at: [middle(left, right, innerWidth), middle(top, bottom, innerHeight)] } : { outside: true };
}"#;

struct Viewport {
    size: (u32, u32),
    theme: Theme,
}

impl Viewport {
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

    fn platform(&self) -> Platform {
        match self.size.0 < 600 {
            true => Platform::Mobile,
            false => Platform::Desktop,
        }
    }
}

#[derive(Debug, Default)]
struct Outcome {
    pictures: Vec<String>,
    actions: Vec<String>,
    problems: Vec<String>,
    console: Vec<String>,
}

pub struct PageShots {
    pub report: Reported,
    pub pictures: Vec<String>,
}

type RenderPage = Arc<dyn Fn(&PageState) -> Result<Option<SampledPage>, String> + Send + Sync>;

pub async fn page_shots(page: &SampledPage, package: Package, test: String) -> PageShots {
    let place = page.place.clone();
    let render: RenderPage = {
        let place = place.clone();
        Arc::new(move |state| render_sample(&package, &test, &place, state))
    };
    let (says, pictures) = match installed().await {
        None => (Ok(NO_CHROME.to_owned()), vec![]),
        Some(program) => match take_shots(&program, page, &render).await {
            Err(why) => (Err(why.to_string()), vec![]),
            Ok(mut outcome) => (outcome.report(), std::mem::take(&mut outcome.pictures)),
        },
    };
    PageShots {
        report: Reported::found(&format!("Its {place}, in pictures"), says),
        pictures,
    }
}

async fn take_shots(
    program: &Path,
    page: &SampledPage,
    render: &RenderPage,
) -> cli_error::Result<Outcome> {
    let shoot = async |chrome: &mut Chrome| {
        let mut outcome = Outcome::default();
        for viewport in &VIEWPORTS {
            let mut session = Session {
                page: page.clone(),
                state: PageState::default(),
                render,
                chrome,
                world: Value::Null,
                actions: vec![],
                problems: vec![],
            };
            let picture = session.shoot(viewport).await?;
            outcome.pictures.push(picture);
            for (all, more) in [
                (&mut outcome.actions, session.actions),
                (&mut outcome.problems, session.problems),
            ] {
                let new: Vec<_> = more.into_iter().filter(|it| !all.contains(it)).collect();
                all.extend(new);
            }
        }
        outcome.console = std::mem::take(&mut chrome.said);
        Ok(outcome)
    };
    within_chrome(program, DRAWS_WITHIN, shoot).await
}

impl Outcome {
    fn report(&self) -> Result<String, String> {
        let sizes = VIEWPORTS.map(|its| format!("{}px wide and {}", its.size.0, its.name()));
        let mut lines = vec![format!("It's {}.", sizes.join(", then "))];
        lines.extend(self.actions.iter().cloned());
        lines.extend(self.problems.iter().cloned());
        if !self.console.is_empty() {
            lines.push("Its console:".to_owned());
            lines.extend(self.console.iter().map(|line| format!("- {line}")));
        }
        let has_errors = self.console.iter().any(|its| its.starts_with("error: "));
        let lines = lines.join("\n");
        match has_errors || !self.problems.is_empty() {
            true => Err(lines),
            false => Ok(lines),
        }
    }
}

struct Session<'a> {
    page: SampledPage,
    state: PageState,
    render: &'a RenderPage,
    chrome: &'a mut Chrome,
    world: Value,
    actions: Vec<String>,
    problems: Vec<String>,
}

fn abbreviated(value: &Value) -> String {
    shortened(&value.to_string(), MAX_CHARS)
}

impl Session<'_> {
    async fn shoot(&mut self, viewport: &Viewport) -> Result<String, String> {
        let files = PageFiles {
            html: self.page.html.clone(),
            code: self.page.code.clone(),
        };
        let document = files.document(&DocumentOptions {
            head: HEAD,
            theme: viewport.theme,
            platform: viewport.platform(),
            style: &viewport.style(),
            state: None,
        });
        let pages = BTreeMap::from([
            (HOST_URL.to_owned(), answers("", HOST_HTML)),
            (
                PAGE_URL.to_owned(),
                answers(&document.policy, &document.html),
            ),
        ]);
        let sized = (viewport.size, viewport.is_dark());
        let target = self.chrome.opens(HOST_URL, pages, sized, false).await?;
        self.chrome.waits_for = "its first frame";
        let tree = self.chrome.ask("Page.getFrameTree", json!({})).await?;
        let frame = &tree["frameTree"]["childFrames"][0]["frame"]["id"];
        let world = json!({"frameId": frame, "worldName": "meh"});
        let mut world = self.chrome.ask("Page.createIsolatedWorld", world).await?;
        self.world = world["executionContextId"].take();
        while self.evaluate_in_host("!!port").await? != true {}
        self.render().await?;
        self.wait_until_idle().await?;
        for name in std::mem::take(&mut self.page.clicks) {
            self.click(&name).await?;
        }
        self.chrome.waits_for = "its picture";
        let (width, height) = viewport.size;
        let picture = self.chrome.pictures((0, width, height)).await?;
        let closes = json!({"targetId": target});
        self.chrome.ask("Target.closeTarget", closes).await?;
        Ok(picture)
    }

    async fn render(&mut self) -> Result<(), String> {
        self.post(&PageEvent::Render {
            at: self.state.at.clone(),
            data: self.page.data.clone(),
            threads: self.page.threads.clone(),
        })
        .await
    }

    async fn post(&mut self, event: &PageEvent) -> Result<(), String> {
        let message = json!(json!(event).to_string());
        self.chrome
            .evaluate_in(None, &format!("post({message})"))
            .await?;
        Ok(())
    }

    async fn evaluate_in_host(&mut self, script: &str) -> Result<Value, String> {
        self.chrome.evaluate_in(Some(&self.world), IS_DRAWN).await?;
        self.chrome.evaluate_in(None, script).await
    }

    async fn wait_until_idle(&mut self) -> Result<(), String> {
        let mut idle = 0;
        for _ in 0..MAX_ROUNDS {
            let requests = self.evaluate_in_host("requests.splice(0)").await?;
            let requests = requests.as_array().into_iter().flatten();
            let mut has_answered = false;
            for message in requests.filter_map(Value::as_str) {
                has_answered |= self.answer(message).await?;
            }
            idle = if has_answered { 0 } else { idle + 1 };
            if idle >= IDLE_AFTER {
                return Ok(());
            }
        }
        Err(NEVER_IDLE.to_owned())
    }

    async fn answer(&mut self, message: &str) -> Result<bool, String> {
        let mut renders = false;
        let (id, answer) = match PageRequest::parse(message) {
            Err(why) => match PageRequest::id_of(message) {
                Some(id) => (id, Err(why)),
                None => return Ok(false),
            },
            Ok(PageRequest::Open { id, target }) => {
                let opened = match target {
                    OpenTarget::At { at, .. } => {
                        self.actions
                            .push(format!("It opened {}.", abbreviated(&at)));
                        renders = true;
                        let at = Some(at);
                        let actions = self.state.actions.clone();
                        self.update(PageState { at, actions }).await
                    }
                    OpenTarget::Thread { thread } => {
                        self.actions.push(format!("It opened the thread {thread}."));
                        Ok(())
                    }
                    OpenTarget::Link { link } => {
                        self.actions.push(format!("It opened {link}."));
                        Ok(())
                    }
                    OpenTarget::Prompt {
                        user_activation: false,
                        ..
                    } => Err(NO_USER_ACTIVATION.to_owned()),
                    OpenTarget::Prompt { text, source, .. } => {
                        let text = sanitize_prompt(&text);
                        if text.trim().is_empty() {
                            Err("the prompt can't be empty".to_owned())
                        } else {
                            let from = source
                                .as_deref()
                                .map(|source| format!(" from {source}"))
                                .unwrap_or_default();
                            self.actions.push(format!(
                                "It opened a prompt{from}: {}.",
                                abbreviated(&json!(text))
                            ));
                            Ok(())
                        }
                    }
                };
                (id, opened.map(|()| None))
            }
            Ok(PageRequest::RunAction { id, .. }) if self.page.place != "panel" => {
                (id, Err(NO_ACTIONS.to_owned()))
            }
            Ok(PageRequest::RunAction {
                id,
                name,
                about,
                confirm,
                ..
            }) => {
                let on = about
                    .as_ref()
                    .map(|its| format!(" about {}", abbreviated(its)));
                let asked = confirm.map(|its| format!(", once {its:?} is confirmed"));
                let (on, asked) = (on.unwrap_or_default(), asked.unwrap_or_default());
                self.actions.push(format!("It ran {name}{on}{asked}."));
                let mut state = self.state.clone();
                state.actions.push(json!({"does": name, "about": about}));
                let result = match self.update(state).await {
                    Ok(()) => {
                        renders = true;
                        ActionResult::Done {
                            thread: None,
                            no_effect: false,
                        }
                    }
                    Err(reason) => ActionResult::Refused { reason },
                };
                (id, Ok(Some(json!(result))))
            }
            Ok(PageRequest::ThreadDetails { id, thread }) => (id, self.details(&thread).map(Some)),
            Ok(PageRequest::Copy { id, text }) => {
                self.actions
                    .push(format!("It copied {}.", abbreviated(&json!(text))));
                (id, Ok(None))
            }
            Ok(PageRequest::Refresh { id }) => {
                self.actions.push("It refreshed.".to_owned());
                renders = true;
                (id, self.update(self.state.clone()).await.map(|()| None))
            }
            Ok(_) => return Ok(false),
        };
        renders &= answer.is_ok();
        self.post(&match answer {
            Ok(result) => PageEvent::Resolved { id, result },
            Err(reason) => PageEvent::Rejected { id, reason },
        })
        .await?;
        if renders {
            self.render().await?;
        }
        Ok(true)
    }

    async fn update(&mut self, state: PageState) -> Result<(), String> {
        let (render, its) = (self.render.clone(), state.clone());
        let rendered = meh_telemetry::blocking(move || render(&its)).await;
        let page = rendered.map_err(|error| error.to_string())??;
        self.page = page.ok_or("There's no HTML there, so it isn't in the pictures")?;
        self.state = state;
        Ok(())
    }

    fn details(&self, thread: &str) -> Result<Value, String> {
        let threads = self.page.threads.as_ref().ok_or(NO_THREADS)?;
        let mut items = threads["items"].as_array().into_iter().flatten();
        if !items.any(|its| its["thread"] == thread) {
            return Err(UNKNOWN_THREAD.to_owned());
        }
        let known = self.page.details.get(thread).cloned();
        Ok(known.unwrap_or_else(
            || json!({"thread": thread, "plan": [], "groups": [], "omitted_groups": 0}),
        ))
    }

    async fn click(&mut self, name: &str) -> Result<(), String> {
        self.chrome.waits_for = "what a click does";
        let find = format!("({FIND_CONTROL})({})", json!(name));
        let found = self.chrome.evaluate_in(Some(&self.world), &find).await?;
        if found["outside"] == true {
            self.problems
                .push(format!("{name:?} is outside of what's seen"));
            return Ok(());
        }
        if !found["at"].is_array() {
            let there = abbreviated(&found["names"]);
            self.problems
                .push(format!("There's no {name:?} to click, only {there}"));
            return Ok(());
        }
        for kind in ["mousePressed", "mouseReleased"] {
            let event = json!({"type": kind, "x": found["at"][0], "y": found["at"][1],
                "button": "left", "clickCount": 1});
            self.chrome.ask("Input.dispatchMouseEvent", event).await?;
        }
        self.wait_until_idle().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use meh_extensions::{Checked, checks};
    use meh_proto::{extension::PageSource, ui::html_page::NO_USER_ACTIVATION};
    use meh_testing::{Requirement, require};

    const ID: &str = "00000000020000000000000002";

    fn page(html: &str, code: &str, clicks: &[&str]) -> SampledPage {
        SampledPage {
            place: "panel".to_owned(),
            html: html.into(),
            code: code.into(),
            data: json!({"text": "Cart page"}),
            threads: Some(json!({"items": [{"thread": ID, "title": "Cart page"}], "omitted": 0})),
            details: json!({ID: {"thread": ID, "plan": [], "groups": [], "omitted_groups": 0, "prompt": "Fix it"}})
                .as_object()
                .cloned()
                .unwrap(),
            clicks: clicks.iter().map(|its| (*its).to_owned()).collect(),
        }
    }

    async fn shoot(page: &SampledPage) -> Outcome {
        let same = page.clone();
        let render: RenderPage = Arc::new(move |state| {
            let data = match &state.at {
                Some(Value::String(text)) => json!({ "text": text }),
                _ => same.data.clone(),
            };
            let page = SampledPage {
                data,
                ..same.clone()
            };
            match state.actions.last() {
                Some(action) if action["does"] == "fails" => Err("No luck".to_owned()),
                _ => Ok(Some(page)),
            }
        });
        shoot_with(page, &render).await
    }

    async fn shoot_with(page: &SampledPage, render: &RenderPage) -> Outcome {
        let program = installed().await;
        require(Requirement::Chrome(program.as_deref()));
        take_shots(&program.unwrap(), page, render).await.unwrap()
    }

    fn color_at(picture: &str, (x, y): (u32, u32)) -> [u8; 3] {
        let picture = STANDARD.decode(picture).unwrap();
        let picture = image::load_from_memory(&picture).unwrap().to_rgb8();
        picture.get_pixel(x, y).0
    }

    #[tokio::test]
    async fn a_page_is_drawn_twice_and_says_what_a_click_did() {
        let html = "<style>body { background: rgb(1, 2, 3) } button { display: block }</style><main></main>";
        let code = "
            const button = (text, onclick) => {
              const it = Object.assign(document.createElement('button'), { textContent: text, onclick });
              document.querySelector('main').append(it);
            };
            meh.on_render(({ data, threads }) => {
              document.querySelector('main').replaceChildren();
              button(data.text, async () => {
                const { prompt } = await meh.thread_details(threads.items[0].thread);
                button(prompt, async () => {
                  const { status } = await meh.run_action('asks', { about: 'it', confirm: 'Ask it?' });
                  if (status === 'done') document.body.style.background = 'rgb(7, 8, 9)';
                });
                button('Next', () => meh.open({ at: 'Step two' }));
              });
            });";
        let mut its = shoot(&page(
            html,
            code,
            &["Cart", "Next", "Step two", "Fix it", "Nobody"],
        ))
        .await;
        assert_eq!(its.pictures.len(), 2);
        for picture in &its.pictures {
            assert_eq!(color_at(picture, (380, 690)), [7, 8, 9]);
        }
        let actions = [
            "It opened \"Step two\".",
            "It ran asks about \"it\", once \"Ask it?\" is confirmed.",
        ];
        assert_eq!(its.actions, actions);
        let missing = "There's no \"Nobody\" to click, only [\"Step two\"]";
        assert_eq!(its.problems, [missing]);
        assert_eq!(its.console, Vec::<String>::new());
        assert!(its.report().unwrap_err().contains(missing));
        its.problems.clear();
        let words = "It's 390px wide and dark, then 1100px wide and light.\n";
        assert!(its.report().unwrap().starts_with(words));
    }

    #[tokio::test]
    async fn what_a_page_may_not_do_is_in_its_console() {
        let code = "
            meh.open({ thread: 'a' }).catch(() => {});
            meh.thread_details('another').catch(() => {});
            fetch('https://example.com/').catch(() => {});
            missing();";
        let its = shoot(&page("", code, &[])).await;
        assert_eq!(its.actions, Vec::<String>::new());
        let said = its.report().unwrap_err();
        for part in [
            NO_USER_ACTIVATION,
            UNKNOWN_THREAD,
            "example.com",
            "missing is not defined",
        ] {
            assert!(said.contains(part), "{part} isn't in {said}");
        }
    }

    #[tokio::test]
    async fn only_a_panel_has_actions() {
        let code = "meh.on_render(() => {
              const it = Object.assign(document.createElement('button'), { textContent: 'Ask' });
              it.onclick = () => meh.run_action('asks').catch(() => {});
              document.body.replaceChildren(it);
            });";
        let page = SampledPage {
            place: "page".to_owned(),
            ..page("", code, &["Ask"])
        };
        let its = shoot(&page).await;
        assert_eq!(
            (its.actions.len(), its.console.len()),
            (0, 1),
            "{:?}",
            its.console
        );
        assert!(its.console[0].contains(NO_ACTIONS), "{:?}", its.console);
    }

    async fn shoot_samples(name: &str, package: &Package, test: &str, opened: &[&str]) {
        let Checked { report, pages } = checks(package, Ok(Some(test.to_owned())));
        assert!(report.iter().all(|its| its.is_fine), "{name}: {report:?}");
        assert!(!pages.is_empty(), "{name} renders no page");
        for page in &pages {
            let render: RenderPage = {
                let (package, test, place) = (package.clone(), test.to_owned(), page.place.clone());
                Arc::new(move |state| render_sample(&package, &test, &place, state))
            };
            let its = shoot_with(page, &render).await;
            its.report().unwrap();
            assert_eq!(its.actions, opened, "{name}");
            let Ok(folder) = std::env::var("MEH_PICTURES") else {
                continue;
            };
            for (picture, viewport) in its.pictures.iter().zip(&VIEWPORTS) {
                let picture = STANDARD.decode(picture).unwrap();
                let to = format!("{folder}/{name}-{}-{}.png", page.place, viewport.name());
                std::fs::write(to, picture).unwrap();
            }
        }
    }

    macro_rules! example {
        ($name:literal, $opened:expr) => {{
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
            let view = PageSource {
                html: VIEW.into(),
                code: VIEW_CODE.into(),
            };
            let package = Package {
                view: Some(view),
                ..Package::new(MANIFEST, CODE)
            };
            shoot_samples($name, &package, TEST, &$opened).await;
        }};
    }

    #[tokio::test]
    async fn the_example_is_drawn_with_the_activity_of_its_sample() {
        example!("progress", [r#"It opened {"only":"working"}."#]);
    }

    #[tokio::test]
    async fn an_accounts_page_is_drawn_with_what_its_service_answers() {
        example!("hours", [r#"It opened {"weeks":4}."#]);
    }

    #[tokio::test]
    async fn graph_is_drawn_with_the_activity_of_its_samples() {
        let test = include_str!("../../../../../extensions/graph/test/main.ts");
        shoot_samples("graph", &meh_bundle::package("graph"), test, &[]).await;
    }

    #[test]
    fn each_viewport_has_the_styles_of_the_app() {
        for viewport in &VIEWPORTS {
            let style = viewport.style();
            assert!(style.contains_key("--meh-background"), "{style:?}");
        }
    }
}
