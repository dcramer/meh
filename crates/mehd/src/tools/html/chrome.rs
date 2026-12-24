use crate::{
    problem::{self, Exit, Problem},
    process::{Process, pipes},
    programs,
    scratch::Scratch,
    search_path,
    words::say,
};
use meh_proto::{
    content::frame::{Hosts, policy},
    extension::{Needed, ours_in},
};
use serde_json::{Value, json};
use std::{
    fs::File,
    path::{Path, PathBuf},
    process::Stdio,
    sync::LazyLock,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout, Command},
    sync::Semaphore,
    time::timeout,
};

const BEFORE: &str = include_str!("../../../../meh-pages/shown.html");
const LOOKS: &str = include_str!("../../../../meh-pages/looks.json");
const ADDRESS: &str = "http://page.meh.localhost/";
const DRAWS_WITHIN: Duration = Duration::from_secs(20);
const AT_ONCE: usize = 2;
const FIRST_HEIGHT: u32 = 240;
const PICTURE_HEIGHT: u32 = 1400;
const MOST_PICTURES: u32 = 4;
const MOST_SAID: usize = 20;
const LONGEST_SAID: usize = 300;
const ERRORS: &str = "errors";
const SOCKET: &str = "SingletonSocket";
const COOKIE: &str = "SingletonCookie";
const STOPPED: &str = "Chrome stopped before the page was drawn";
const OPTIONS: [&str; 13] = [
    "--headless",
    "--remote-debugging-pipe",
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-background-networking",
    "--disable-component-update",
    "--disable-default-apps",
    "--disable-extensions",
    "--disable-features=MacAppCodeSignClone",
    "--disable-sync",
    "--hide-scrollbars",
    "--password-store=basic",
    "--use-mock-keychain",
];
const WITH_ITS_PIPES: &str = r#"exec "$0" "$@" 3<&0 4>&1 </dev/null >/dev/null"#;
const IS_DRAWN: &str = "document.fonts.ready.then(() => \
    new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))))";
const ON_ITS_CARD: &str = "(card) => { const root = document.documentElement; \
    const isClear = (part) => { const its = getComputedStyle(part); \
    return its.backgroundColor === 'rgba(0, 0, 0, 0)' && its.backgroundImage === 'none'; }; \
    if ([root, document.body].every(isClear)) root.style.background = card; }";
const SIZE: &str = "(() => { const root = document.documentElement; \
    const below = root.scrollHeight > root.clientHeight ? root.scrollHeight : 0; \
    return [root.scrollWidth, Math.ceil(Math.max(root.getBoundingClientRect().height, below))]; })()";

static DRAWING: Semaphore = Semaphore::const_new(AT_ONCE);
static BROWSERS: LazyLock<Vec<Needed>> = LazyLock::new(|| {
    ours_in(meh_bundle::manifest("browser")).map_or_else(|_| vec![], |ours| ours.server.requires)
});
static LOOK: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(LOOKS).unwrap_or_default());

pub struct Page {
    pub html: String,
    pub width: u32,
    pub is_dark: bool,
}

pub struct Drawn {
    pub width: u32,
    pub height: u32,
    pub content_width: u32,
    pub pictured: u32,
    pub pictures: Vec<String>,
    pub said: Vec<String>,
}

impl Page {
    pub async fn draw(&self) -> problem::Result<Drawn> {
        let program = installed().await.ok_or_else(no_chrome)?;
        self.draw_with(&program, DRAWS_WITHIN).await
    }

    async fn draw_with(&self, program: &Path, within: Duration) -> problem::Result<Drawn> {
        let _turn = DRAWING.acquire().await.map_err(say)?;
        let profile = Profile(Scratch::new().map_err(say)?);
        let errors = File::create(profile.0.join(ERRORS)).map_err(say)?;
        let mut child = Command::new("sh")
            .args(["-c", WITH_ITS_PIPES])
            .arg(program)
            .args(OPTIONS)
            .arg(format!("--user-data-dir={}", profile.0.display()))
            .arg("about:blank")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(errors)
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .map_err(say)?;
        let (output, input) = pipes(&mut child)?;
        let process = Process::new(child);
        let mut chrome = Chrome {
            input,
            output: BufReader::new(output),
            last: 0,
            started_in: None,
            waits_for: "Chrome to get ready",
            session: None,
            page: self.answer(),
            is_loaded: false,
            said: vec![],
        };
        let drawn = timeout(within, chrome.draw(self)).await;
        process.kill().await;
        let why = match drawn {
            Ok(Ok(drawn)) => return Ok(drawn),
            Ok(Err(why)) if why != STOPPED => return Err(why.into()),
            Ok(Err(why)) => why,
            Err(_) => late(within, chrome.started_in, chrome.waits_for),
        };
        Err(match last_words(&profile.0) {
            Some(said) => format!("{why}. The last error Chrome wrote: {said}").into(),
            None => why.into(),
        })
    }

    fn look(&self) -> &Value {
        &LOOK[if self.is_dark { "dark" } else { "light" }]
    }

    fn answer(&self) -> Value {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let header = |name: &str, value: String| json!({"name": name, "value": value});
        json!({
            "responseCode": 200,
            "responseHeaders": [
                header("Content-Type", "text/html; charset=utf-8".to_owned()),
                header("Content-Security-Policy", policy(&Hosts::default())),
            ],
            "body": STANDARD.encode([BEFORE, &self.html].concat()),
        })
    }
}

fn no_chrome() -> Problem {
    Problem {
        exit: Exit::Refused,
        ..Problem::from("there's no Chrome on this device to draw it with")
    }
    .hint("html_show without a check. Don't install one for this")
}

async fn installed() -> Option<PathBuf> {
    let path = search_path::first().await.map(|(_, path)| path);
    let path = path.or_else(|| std::env::var("PATH").ok());
    let path = path.unwrap_or_default();
    programs::places(&BROWSERS, &path).into_values().next()
}

fn late(within: Duration, started_in: Option<Duration>, waits_for: &str) -> String {
    let within = within.as_secs();
    let Some(started_in) = started_in else {
        return format!("Chrome didn't start within {within} s");
    };
    format!(
        "the page wasn't drawn within {within} s. Chrome took {:.1} s to start, and was still waiting for {waits_for}",
        started_in.as_secs_f32()
    )
}

fn last_words(scratch: &Path) -> Option<String> {
    let said = std::fs::read(scratch.join(ERRORS)).ok()?;
    let said = String::from_utf8_lossy(&said);
    let last = said.lines().rfind(|line| !line.trim().is_empty())?;
    Some(last.chars().take(LONGEST_SAID).collect())
}

struct Profile(Scratch);

impl Drop for Profile {
    fn drop(&mut self) {
        let socket = std::fs::read_link(self.0.join(SOCKET));
        let Some(beside) = socket.as_deref().ok().and_then(Path::parent) else {
            return;
        };
        for name in [SOCKET, COOKIE] {
            let _ = std::fs::remove_file(beside.join(name));
        }
        let _ = std::fs::remove_dir(beside);
    }
}

struct Chrome {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    last: u64,
    started_in: Option<Duration>,
    waits_for: &'static str,
    session: Option<String>,
    page: Value,
    is_loaded: bool,
    said: Vec<String>,
}

impl Chrome {
    async fn draw(&mut self, page: &Page) -> Result<Drawn, String> {
        let begun = Instant::now();
        let blank = json!({"url": "about:blank"});
        let target = self.ask("Target.createTarget", blank).await?["targetId"].take();
        self.started_in = Some(begun.elapsed());
        let attach = json!({"targetId": target, "flatten": true});
        let attached = self.ask("Target.attachToTarget", attach).await?;
        self.session = attached["sessionId"].as_str().map(str::to_owned);
        for part in ["Page", "Runtime", "Log"] {
            self.ask(&format!("{part}.enable"), json!({})).await?;
        }
        let everything = json!({"patterns": [{"urlPattern": "*"}]});
        self.ask("Fetch.enable", everything).await?;
        let look = page.look();
        let scheme = if page.is_dark { "dark" } else { "light" };
        let media = json!({"features": [{"name": "prefers-color-scheme", "value": scheme}]});
        self.ask("Emulation.setEmulatedMedia", media).await?;
        self.resize(page.width, FIRST_HEIGHT).await?;
        self.waits_for = "the page to load";
        let mut address = url::Url::parse(ADDRESS).map_err(say)?;
        address.set_fragment(Some(&encoded(&look.to_string())));
        let opened = self
            .ask("Page.navigate", json!({"url": address.as_str()}))
            .await?;
        if let Some(why) = opened["errorText"].as_str() {
            return Err(format!("the page didn't open: {why}"));
        }
        while !self.is_loaded {
            self.hear().await?;
        }
        self.waits_for = "its fonts and its first frame";
        let card = &look["colours"]["raise"];
        self.evaluate(&format!("({ON_ITS_CARD})({card})")).await?;
        self.evaluate(IS_DRAWN).await?;
        self.waits_for = "its size";
        let size = self.evaluate(SIZE).await?;
        let of = |at: usize| u32::try_from(size[at].as_u64().unwrap_or_default());
        let (content_width, height) = (of(0).map_err(say)?, of(1).map_err(say)?.max(1));
        let pictured = height.min(PICTURE_HEIGHT * MOST_PICTURES);
        self.waits_for = "a frame at its full height";
        self.resize(page.width, pictured).await?;
        self.evaluate(IS_DRAWN).await?;
        self.waits_for = "its pictures";
        let mut pictures = vec![];
        for top in (0..pictured).step_by(PICTURE_HEIGHT as usize) {
            let tall = PICTURE_HEIGHT.min(pictured - top);
            let clip = json!({"x": 0, "y": top, "width": page.width, "height": tall, "scale": 1});
            let asked = json!({"format": "png", "clip": clip});
            let picture = self.ask("Page.captureScreenshot", asked).await?;
            pictures.extend(picture["data"].as_str().map(str::to_owned));
        }
        Ok(Drawn {
            width: page.width,
            height,
            content_width,
            pictured,
            pictures,
            said: std::mem::take(&mut self.said),
        })
    }

    async fn resize(&mut self, width: u32, height: u32) -> Result<Value, String> {
        let size =
            json!({"width": width, "height": height, "deviceScaleFactor": 1, "mobile": false});
        self.ask("Emulation.setDeviceMetricsOverride", size).await
    }

    async fn evaluate(&mut self, script: &str) -> Result<Value, String> {
        let asked = json!({"expression": script, "awaitPromise": true, "returnByValue": true});
        let mut answer = self.ask("Runtime.evaluate", asked).await?;
        Ok(answer["result"]["value"].take())
    }

    async fn ask(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.send(method, params).await?;
        loop {
            let mut message = self.hear().await?;
            if message["id"] != id {
                continue;
            }
            return match message["error"]["message"].as_str() {
                Some(why) => Err(format!("Chrome refused {method}: {why}")),
                None => Ok(message["result"].take()),
            };
        }
    }

    async fn send(&mut self, method: &str, params: Value) -> Result<u64, String> {
        self.last += 1;
        let mut message = json!({"id": self.last, "method": method, "params": params});
        if let Some(session) = &self.session {
            message["sessionId"] = json!(session);
        }
        let mut bytes = message.to_string().into_bytes();
        bytes.push(0);
        self.input.write_all(&bytes).await.map_err(|_| STOPPED)?;
        Ok(self.last)
    }

    async fn hear(&mut self) -> Result<Value, String> {
        let mut bytes = vec![];
        let read = self.output.read_until(0, &mut bytes).await;
        if read.map_err(say)? == 0 {
            return Err(STOPPED.to_owned());
        }
        bytes.pop();
        let message: Value = serde_json::from_slice(&bytes).map_err(say)?;
        let params = &message["params"];
        match message["method"].as_str().unwrap_or_default() {
            "Page.loadEventFired" => self.is_loaded = true,
            "Fetch.requestPaused" => self.answer(params).await?,
            "Runtime.consoleAPICalled" => {
                let words = params["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(in_words);
                let kind = params["type"].as_str().unwrap_or("log");
                self.note(kind, &words.collect::<Vec<_>>().join(" "));
            }
            "Runtime.exceptionThrown" => {
                let what = &params["exceptionDetails"];
                let thrown = what["exception"]["description"].as_str();
                let text = thrown.or_else(|| what["text"].as_str()).unwrap_or_default();
                self.note("error", text);
            }
            "Log.entryAdded" => {
                let entry = &params["entry"];
                let kind = entry["level"].as_str().unwrap_or("log");
                self.note(kind, entry["text"].as_str().unwrap_or_default());
            }
            _ => {}
        }
        Ok(message)
    }

    async fn answer(&mut self, paused: &Value) -> Result<(), String> {
        let id = &paused["requestId"];
        let url = paused["request"]["url"].as_str().unwrap_or_default();
        let is_the_page = url == ADDRESS && paused["resourceType"] == "Document";
        if is_the_page {
            let mut page = self.page.clone();
            page["requestId"] = id.clone();
            self.send("Fetch.fulfillRequest", page).await?;
        } else {
            let refused = json!({"requestId": id, "errorReason": "BlockedByClient"});
            self.send("Fetch.failRequest", refused).await?;
        }
        Ok(())
    }

    fn note(&mut self, kind: &str, text: &str) {
        let line: String = text.chars().take(LONGEST_SAID).collect();
        let line = format!("{kind}: {}", line.replace('\n', " "));
        if self.said.len() < MOST_SAID && !self.said.contains(&line) {
            self.said.push(line);
        }
    }
}

fn in_words(said: &Value) -> String {
    match &said["value"] {
        Value::Null => said["description"].as_str().unwrap_or("null").to_owned(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn encoded(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};

    #[test]
    fn it_looks_for_the_browsers_the_extension_lists() {
        let [chrome] = &BROWSERS[..] else {
            panic!("{:?}", *BROWSERS);
        };
        assert!(!chrome.programs().is_empty() && !chrome.apps().is_empty());
    }

    #[test]
    fn a_page_is_drawn_in_the_apps_own_look() {
        for is_dark in [true, false] {
            let page = Page {
                html: String::new(),
                width: 700,
                is_dark,
            };
            assert_eq!(page.look()["isDark"], is_dark);
            assert!(page.look()["colours"]["raise"].is_string());
        }
    }

    async fn drawn(html: &str) -> Option<Drawn> {
        let page = Page {
            html: html.to_owned(),
            width: 700,
            is_dark: true,
        };
        let program = installed().await?;
        Some(page.draw_with(&program, DRAWS_WITHIN).await.unwrap())
    }

    #[tokio::test]
    async fn a_page_is_pictured_whole_and_says_what_went_wrong() {
        let html = "<!doctype html><style>body { margin: 0 } div { width: 900px; height: 3000px; \
                    background: rgb(1, 2, 3) }</style><div></div><img src='https://example.com/a.png'>\
                    <script>console.log('drew', 2); missing()</script>";
        let Some(drawn) = drawn(html).await else {
            return;
        };
        assert_eq!((drawn.width, drawn.content_width), (700, 12 + 900));
        assert!(drawn.height >= 3000, "{}", drawn.height);
        assert_eq!(drawn.pictures.len(), 3);
        let first = STANDARD.decode(&drawn.pictures[0]).unwrap();
        let first = image::load_from_memory(&first).unwrap().to_rgb8();
        assert_eq!(first.dimensions(), (700, PICTURE_HEIGHT));
        assert_eq!(first.get_pixel(350, 700).0, [1, 2, 3]);
        let said = drawn.said.join("\n");
        for part in ["log: drew 2", "missing is not defined", "example.com"] {
            assert!(said.contains(part), "{said}");
        }
    }

    #[tokio::test]
    async fn a_frame_shows_what_is_written_in_it_and_one_with_an_address_is_told() {
        let written = "<style>body { margin: 0 } iframe { border: 0; display: block }</style>\
                       <iframe srcdoc=\"<body style='background: rgb(7, 8, 9)'>\"></iframe>";
        let Some(drawn) = drawn(written).await else {
            return;
        };
        let picture = STANDARD.decode(&drawn.pictures[0]).unwrap();
        let picture = image::load_from_memory(&picture).unwrap().to_rgb8();
        assert_eq!(picture.get_pixel(20, 20).0, [7, 8, 9]);
        assert_eq!(drawn.said, Vec::<String>::new());
        for address in ["https://example.com/", "data:text/html,Hi"] {
            let page = format!("<iframe src='{address}'></iframe>");
            let said = self::drawn(&page).await.unwrap().said.join("\n");
            assert!(said.contains("frame-src"), "{address}: {said}");
        }
    }

    #[tokio::test]
    async fn it_wears_the_colours_and_keeps_its_margin_when_the_page_resets_its_own() {
        let html = "<style>* { margin: 0; padding: 0 } p { width: 50%; height: 90px; background: var(--news) }\
                    </style><p></p>";
        let Some(drawn) = drawn(html).await else {
            return;
        };
        assert_eq!((drawn.height, drawn.said.len()), (90 + 2 * 12, 0));
        let picture = STANDARD.decode(&drawn.pictures[0]).unwrap();
        let picture = image::load_from_memory(&picture).unwrap().to_rgb8();
        for (at, name) in [(11, "raise"), (12, "news"), (600, "raise")] {
            let [red, green, blue] = picture.get_pixel(at, 20).0;
            let drawn = format!("#{red:02x}{green:02x}{blue:02x}");
            assert_eq!(LOOK["dark"]["colours"][name], drawn, "{name}");
        }
    }

    #[tokio::test]
    async fn a_page_keeps_a_ground_of_its_own() {
        let Some(drawn) = drawn("<body style='background: rgb(4, 5, 6)'>Hi").await else {
            return;
        };
        let picture = STANDARD.decode(&drawn.pictures[0]).unwrap();
        let picture = image::load_from_memory(&picture).unwrap().to_rgb8();
        assert_eq!(picture.get_pixel(699, 0).0, [4, 5, 6]);
    }

    #[tokio::test]
    async fn a_browser_that_stops_says_why() {
        let folder = meh_testing::Folder::new();
        let program = folder.join("chrome");
        let script = "#!/bin/sh\necho 'no room to draw' >&2\n";
        std::fs::write(&program, script).unwrap();
        let can_run = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&program, can_run).unwrap();
        let page = Page {
            html: "<p>Hi".to_owned(),
            width: 700,
            is_dark: true,
        };
        let why = page.draw_with(&program, DRAWS_WITHIN).await.err().unwrap();
        assert!(why.to_string().contains("no room to draw"), "{why}");
        std::fs::write(&program, "#!/bin/sh\nexec sleep 60\n").unwrap();
        let why = page
            .draw_with(&program, Duration::ZERO)
            .await
            .err()
            .unwrap();
        assert_eq!(why.to_string(), "Chrome didn't start within 0 s");
    }

    #[test]
    fn what_chrome_keeps_beside_its_profile_goes_with_it() {
        let folder = meh_testing::Folder::new();
        let beside = folder.join("com.google.Chrome.LoNfM5");
        std::fs::create_dir(&beside).unwrap();
        let profile = Profile(Scratch::within(&folder).unwrap());
        for name in [SOCKET, COOKIE] {
            std::fs::write(beside.join(name), "").unwrap();
            std::os::unix::fs::symlink(beside.join(name), profile.0.join(name)).unwrap();
        }
        let at = profile.0.to_path_buf();
        drop(profile);
        assert!(!at.exists() && !beside.exists());
    }

    #[test]
    fn a_page_that_took_too_long_says_where_it_got_to() {
        let started_in = Some(Duration::from_millis(17_240));
        assert_eq!(
            late(DRAWS_WITHIN, started_in, "the page to load"),
            "the page wasn't drawn within 20 s. Chrome took 17.2 s to start, and was still waiting for \
             the page to load"
        );
    }
}
