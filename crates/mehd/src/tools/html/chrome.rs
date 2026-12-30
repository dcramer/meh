use crate::{
    cli_error::{self, CliError, ExitCode},
    process::{Process, pipes},
    program_lookup, search_path,
};
use meh_daemon_common::{formatting::error_string, temp_dir::TempDir};
use meh_proto::{
    content::frame::{Hosts, policy},
    extension::{RequiredProgram, ours_in},
    ui::{
        artifact::{
            ArtifactDocumentOptions, bundle_csp, prepare_bundle_assets, sample_check_fixtures,
        },
        html_page::{Platform, Theme},
    },
};
use rand::RngExt as _;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::File,
    path::{Path, PathBuf},
    process::Stdio,
    sync::LazyLock,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout, Command},
    sync::{Semaphore, oneshot},
    time::timeout,
};

const BEFORE: &str = include_str!("../../../../meh-pages/shown.html");
const LOOKS: &str = include_str!("../../../../meh-pages/looks.json");
const ADDRESS: &str = "http://page.meh.localhost/";
const ARTIFACT_ORIGIN: &str = "http://artifact.meh.localhost/";
pub const DRAWS_WITHIN: Duration = Duration::from_secs(20);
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
const OPTIONS: [&str; 16] = [
    "--headless",
    "--remote-debugging-pipe",
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-background-networking",
    "--disable-component-update",
    "--disable-crash-reporter",
    "--disable-default-apps",
    "--disable-extensions",
    "--disable-features=MacAppCodeSignClone,IsolateSandboxedIframes",
    "--disable-sync",
    "--hide-scrollbars",
    "--password-store=basic",
    "--proxy-bypass-list=<-loopback>",
    "--proxy-server=http://127.0.0.1:9",
    "--use-mock-keychain",
];
const WITH_ITS_PIPES: &str = r#"exec "$0" "$@" 3<&0 4>&1 </dev/null >/dev/null"#;
pub const IS_DRAWN: &str = "document.fonts.ready.then(() => \
    new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))))";
const ON_ITS_CARD: &str = "(card) => { const root = document.documentElement; \
    const isClear = (part) => { const its = getComputedStyle(part); \
    return its.backgroundColor === 'rgba(0, 0, 0, 0)' && its.backgroundImage === 'none'; }; \
    if ([root, document.body].every(isClear)) root.style.background = card; }";
const SIZE: &str = "(() => { const root = document.documentElement; \
    const below = root.scrollHeight > root.clientHeight ? root.scrollHeight : 0; \
    return [root.scrollWidth, Math.ceil(Math.max(root.getBoundingClientRect().height, below))]; })()";

static DRAWING: Semaphore = Semaphore::const_new(AT_ONCE);
static BROWSERS: LazyLock<Vec<RequiredProgram>> = LazyLock::new(|| {
    ours_in(meh_bundle::manifest("browser")).map_or_else(|_| vec![], |ours| ours.server.requires)
});
pub static LOOK: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(LOOKS).unwrap_or_default());

pub struct Page {
    pub html: String,
    pub width: u32,
    pub is_dark: bool,
}

pub struct ArtifactBundlePage {
    pub artifact_id: String,
    pub artifact_name: String,
    pub scope_kind: String,
    pub scope_id: String,
    pub version: u64,
    pub files: BTreeMap<String, Vec<u8>>,
    pub state: Value,
    pub width: u32,
    pub is_dark: bool,
    pub is_mobile: bool,
    pub script: Option<String>,
}

impl ArtifactBundlePage {
    pub async fn draw(&self) -> cli_error::Result<Drawn> {
        let program = installed().await.ok_or_else(no_chrome)?;
        within_chrome(&program, DRAWS_WITHIN, async |chrome| {
            chrome.draw_artifact_bundle(self).await
        })
        .await
    }

    fn look(&self) -> &Value {
        &LOOK["looks"][if self.is_dark { "dark" } else { "light" }]
    }

    fn style_vars(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let look = self.look();
        if let Some(colours) = look["colours"].as_object() {
            let mappings = [
                ("background", "ink"),
                ("raised", "raise"),
                ("raised-more", "raise_2"),
                ("line", "branch"),
                ("text", "text"),
                ("quiet", "quiet"),
                ("focus", "focus"),
                ("needs-you", "needs_you"),
                ("failed", "failed"),
                ("news", "news"),
                ("added", "added"),
                ("removed", "removed"),
            ];
            for (css, key) in mappings {
                if let Some(hex) = colours.get(key).and_then(Value::as_str) {
                    out.insert(format!("--meh-{css}"), hex.to_owned());
                }
            }
            let terminal_fallbacks = [
                ("red", "failed"),
                ("green", "added"),
                ("yellow", "needs_you"),
                ("blue", "news"),
                ("magenta", "merged"),
                ("cyan", "focus"),
            ];
            for (css, key) in terminal_fallbacks {
                if let Some(hex) = colours.get(key).and_then(Value::as_str) {
                    out.insert(format!("--meh-{css}"), hex.to_owned());
                }
            }
        }
        out.insert(
            "--meh-font".to_owned(),
            "\"Geist\", system-ui, sans-serif".to_owned(),
        );
        out.insert(
            "--meh-mono".to_owned(),
            "\"Geist Mono\", ui-monospace, monospace".to_owned(),
        );
        out
    }
}

fn artifact_asset_url(base_origin: &str, token: &str, rel: &str) -> Result<String, String> {
    let mut url = url::Url::parse(base_origin).map_err(error_string)?;
    {
        let mut segments = url
            .path_segments_mut()
            .map_err(|()| "invalid artifact base URL".to_owned())?;
        segments.clear();
        segments.push(token);
        segments.extend(rel.split('/'));
    }
    Ok(url.into())
}

fn binary_answer_with_csp(mime: &str, csp: &str, bytes: &[u8]) -> Value {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let header = |name: &str, value: &str| json!({"name": name, "value": value});
    json!({
        "responseCode": 200,
        "responseHeaders": [
            header("Content-Type", mime),
            header("Content-Security-Policy", csp),
            header("Access-Control-Allow-Origin", "*"),
            header("Cross-Origin-Resource-Policy", "cross-origin"),
            header("X-Content-Type-Options", "nosniff"),
            header("Referrer-Policy", "no-referrer"),
        ],
        "body": STANDARD.encode(bytes),
    })
}

pub struct Drawn {
    pub width: u32,
    pub height: u32,
    pub content_width: u32,
    pub pictured: u32,
    pub pictures: Vec<String>,
    pub said: Vec<String>,
    pub script_result: Option<Value>,
    pub script_error: Option<String>,
}

impl Page {
    pub async fn draw(&self) -> cli_error::Result<Drawn> {
        let program = installed().await.ok_or_else(no_chrome)?;
        self.draw_with(&program, DRAWS_WITHIN).await
    }

    async fn draw_with(&self, program: &Path, within: Duration) -> cli_error::Result<Drawn> {
        within_chrome(program, within, async |chrome| chrome.draw(self).await).await
    }

    fn look(&self) -> &Value {
        &LOOK["looks"][if self.is_dark { "dark" } else { "light" }]
    }

    fn answer(&self) -> Value {
        answers(&policy(&Hosts::default()), &[BEFORE, &self.html].concat())
    }
}

pub fn answers(policy: &str, html: &str) -> Value {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let header = |name: &str, value: &str| json!({"name": name, "value": value});
    json!({
        "responseCode": 200,
        "responseHeaders": [
            header("Content-Type", "text/html; charset=utf-8"),
            header("Content-Security-Policy", policy),
        ],
        "body": STANDARD.encode(html),
    })
}

pub async fn within_chrome<T>(
    program: &Path,
    within: Duration,
    does: impl AsyncFnOnce(&mut Chrome) -> Result<T, String>,
) -> cli_error::Result<T> {
    let turn = DRAWING.acquire().await.map_err(error_string)?;
    let profile = Profile(TempDir::new().map_err(error_string)?);
    let errors = File::create(profile.0.join(ERRORS)).map_err(error_string)?;
    let mut child = Command::new("sh")
        .args(["-c", WITH_ITS_PIPES])
        .arg(program)
        .args(OPTIONS)
        .arg(format!("--user-data-dir={}", profile.0.display()))
        .arg("about:blank")
        .env("XDG_CONFIG_HOME", profile.0.join("config"))
        .env("XDG_CACHE_HOME", profile.0.join("cache"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(errors)
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(error_string)?;
    let (output, input) = pipes(&mut child)?;
    let process = Process::new(child);
    let (running, is_over) = oneshot::channel::<()>();
    let closing = tokio::spawn(async move {
        let _ = is_over.await;
        process.kill().await;
        (profile, turn)
    });
    let mut chrome = Chrome {
        input,
        output: BufReader::new(output),
        last: 0,
        started_in: None,
        waits_for: "Chrome to get ready",
        session: None,
        pages: BTreeMap::new(),
        assets: BTreeMap::new(),
        is_loaded: false,
        said: vec![],
    };
    let done = timeout(within, does(&mut chrome)).await;
    drop(running);
    let (profile, _turn) = closing.await.map_err(error_string)?;
    let why = match done {
        Ok(Ok(done)) => return Ok(done),
        Ok(Err(why)) if why != STOPPED => return Err(why.into()),
        Ok(Err(why)) => why,
        Err(_) => late(within, chrome.started_in, chrome.waits_for),
    };
    Err(match last_words(&profile.0) {
        Some(said) => format!("{why}. The last error Chrome wrote: {said}").into(),
        None => why.into(),
    })
}

fn no_chrome() -> CliError {
    CliError {
        exit: ExitCode::Refused,
        ..CliError::from("there's no Chrome on this device to draw it with")
    }
    .hint("html_show without a check. Don't install one for this")
}

pub async fn installed() -> Option<PathBuf> {
    let path = search_path::first().await.map(|(_, path)| path);
    let path = path.or_else(|| std::env::var("PATH").ok());
    let path = path.unwrap_or_default();
    program_lookup::find_programs(&BROWSERS, &path)
        .into_values()
        .next()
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

fn last_words(profile_dir: &Path) -> Option<String> {
    let said = std::fs::read(profile_dir.join(ERRORS)).ok()?;
    let said = String::from_utf8_lossy(&said);
    let last = said.lines().rfind(|line| !line.trim().is_empty())?;
    Some(last.chars().take(LONGEST_SAID).collect())
}

struct Profile(TempDir);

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

pub struct Chrome {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    last: u64,
    started_in: Option<Duration>,
    pub waits_for: &'static str,
    session: Option<String>,
    pages: BTreeMap<String, Value>,
    assets: BTreeMap<String, Value>,
    is_loaded: bool,
    pub said: Vec<String>,
}

impl Chrome {
    pub async fn opens(
        &mut self,
        address: &str,
        pages: BTreeMap<String, Value>,
        (size, is_dark): ((u32, u32), bool),
        touch: bool,
    ) -> Result<Value, String> {
        self.pages = pages;
        self.session = None;
        self.is_loaded = false;
        let begun = Instant::now();
        let blank = json!({"url": "about:blank"});
        let target = self.ask("Target.createTarget", blank).await?["targetId"].take();
        self.started_in.get_or_insert_with(|| begun.elapsed());
        let attach = json!({"targetId": target, "flatten": true});
        let attached = self.ask("Target.attachToTarget", attach).await?;
        self.session = attached["sessionId"].as_str().map(str::to_owned);
        for part in ["Page", "Runtime", "Log"] {
            self.ask(&format!("{part}.enable"), json!({})).await?;
        }
        let everything = json!({"patterns": [{"urlPattern": "*"}]});
        self.ask("Fetch.enable", everything).await?;
        let scheme = if is_dark { "dark" } else { "light" };
        let media = json!({"features": [
            {"name": "prefers-color-scheme", "value": scheme},
            {"name": "prefers-reduced-motion", "value": "reduce"},
        ]});
        self.ask("Emulation.setEmulatedMedia", media).await?;
        if touch {
            self.ask(
                "Emulation.setTouchEmulationEnabled",
                json!({"enabled": true}),
            )
            .await?;
        }
        self.resize(size.0, size.1).await?;
        self.waits_for = "the page to load";
        let opened = self.ask("Page.navigate", json!({"url": address})).await?;
        if let Some(why) = opened["errorText"].as_str() {
            return Err(format!("the page didn't open: {why}"));
        }
        while !self.is_loaded {
            self.hear().await?;
        }
        Ok(target)
    }

    async fn draw_artifact_bundle(&mut self, bundle: &ArtifactBundlePage) -> Result<Drawn, String> {
        let look = bundle.look();
        let token = format!("{:032x}", rand::rng().random::<u128>());
        let csp = bundle_csp(ARTIFACT_ORIGIN, &token);
        let options = ArtifactDocumentOptions {
            theme: if bundle.is_dark {
                Theme::Dark
            } else {
                Theme::Light
            },
            platform: if bundle.is_mobile {
                Platform::Mobile
            } else {
                Platform::Desktop
            },
            style: bundle.style_vars(),
            initial_state: bundle.state.clone(),
            state_rev: 0,
            state_schema_version: 1,
            pending: 0,
            has_conflict: false,
            view_state: None,
            check_fixtures: Some(sample_check_fixtures(
                &bundle.artifact_id,
                &bundle.artifact_name,
                &bundle.scope_kind,
                &bundle.scope_id,
                bundle.version,
            )),
        };
        let (index_bytes, bundle_assets) = prepare_bundle_assets(&bundle.files, &options)
            .ok_or_else(|| "artifact bundle is missing index.html".to_owned())?;
        let index_url = artifact_asset_url(
            ARTIFACT_ORIGIN,
            &token,
            meh_proto::living_artifact::INDEX_HTML,
        )?;
        let mut assets = BTreeMap::new();
        for (rel, (mime, bytes)) in &bundle_assets {
            let asset_url = artifact_asset_url(ARTIFACT_ORIGIN, &token, rel)?;
            assets.insert(asset_url, binary_answer_with_csp(mime, &csp, bytes));
        }
        self.assets = assets;
        let pages = BTreeMap::from([(
            index_url.clone(),
            binary_answer_with_csp("text/html; charset=utf-8", &csp, &index_bytes),
        )]);
        let sized = ((bundle.width, FIRST_HEIGHT), bundle.is_dark);
        self.opens(&index_url, pages, sized, bundle.is_mobile)
            .await?;
        self.waits_for = "its fonts and its first frame";
        let card = &look["colours"]["raise"];
        self.evaluate(&format!("({ON_ITS_CARD})({card})")).await?;
        self.evaluate(IS_DRAWN).await?;
        let (script_result, script_error) = if let Some(script) = bundle.script.as_deref() {
            self.waits_for = "its check script";
            let outcome = self.run_check_script(script).await?;
            self.evaluate(IS_DRAWN).await?;
            outcome
        } else {
            (None, None)
        };
        self.waits_for = "its size";
        let size = self.evaluate(SIZE).await?;
        let of = |at: usize| u32::try_from(size[at].as_u64().unwrap_or_default());
        let (content_width, height) = (
            of(0).map_err(error_string)?,
            of(1).map_err(error_string)?.max(1),
        );
        let pictured = height.min(PICTURE_HEIGHT * MOST_PICTURES);
        self.waits_for = "a frame at its full height";
        self.resize(bundle.width, pictured).await?;
        self.evaluate(IS_DRAWN).await?;
        self.waits_for = "its pictures";
        let mut pictures = vec![];
        for top in (0..pictured).step_by(PICTURE_HEIGHT as usize) {
            let tall = PICTURE_HEIGHT.min(pictured - top);
            pictures.push(self.pictures((top, bundle.width, tall)).await?);
        }
        Ok(Drawn {
            width: bundle.width,
            height,
            content_width,
            pictured,
            pictures,
            said: std::mem::take(&mut self.said),
            script_result,
            script_error,
        })
    }

    async fn draw(&mut self, page: &Page) -> Result<Drawn, String> {
        self.assets.clear();
        let look = page.look();
        let mut address = url::Url::parse(ADDRESS).map_err(error_string)?;
        address.set_fragment(Some(&encoded(&look.to_string())));
        let pages = BTreeMap::from([(ADDRESS.to_owned(), page.answer())]);
        let sized = ((page.width, FIRST_HEIGHT), page.is_dark);
        self.opens(address.as_str(), pages, sized, false).await?;
        self.waits_for = "its fonts and its first frame";
        let card = &look["colours"]["raise"];
        self.evaluate(&format!("({ON_ITS_CARD})({card})")).await?;
        self.evaluate(IS_DRAWN).await?;
        self.waits_for = "its size";
        let size = self.evaluate(SIZE).await?;
        let of = |at: usize| u32::try_from(size[at].as_u64().unwrap_or_default());
        let (content_width, height) = (
            of(0).map_err(error_string)?,
            of(1).map_err(error_string)?.max(1),
        );
        let pictured = height.min(PICTURE_HEIGHT * MOST_PICTURES);
        self.waits_for = "a frame at its full height";
        self.resize(page.width, pictured).await?;
        self.evaluate(IS_DRAWN).await?;
        self.waits_for = "its pictures";
        let mut pictures = vec![];
        for top in (0..pictured).step_by(PICTURE_HEIGHT as usize) {
            let tall = PICTURE_HEIGHT.min(pictured - top);
            pictures.push(self.pictures((top, page.width, tall)).await?);
        }
        Ok(Drawn {
            width: page.width,
            height,
            content_width,
            pictured,
            pictures,
            said: std::mem::take(&mut self.said),
            script_result: None,
            script_error: None,
        })
    }

    pub async fn pictures(
        &mut self,
        (top, width, tall): (u32, u32, u32),
    ) -> Result<String, String> {
        let clip = json!({"x": 0, "y": top, "width": width, "height": tall, "scale": 1});
        let asked = json!({"format": "png", "clip": clip});
        let mut picture = self.ask("Page.captureScreenshot", asked).await?;
        match picture["data"].take() {
            Value::String(data) => Ok(data),
            _ => Err("Chrome gave no picture".to_owned()),
        }
    }

    async fn resize(&mut self, width: u32, height: u32) -> Result<Value, String> {
        let size =
            json!({"width": width, "height": height, "deviceScaleFactor": 1, "mobile": false});
        self.ask("Emulation.setDeviceMetricsOverride", size).await
    }

    async fn run_check_script(
        &mut self,
        script: &str,
    ) -> Result<(Option<Value>, Option<String>), String> {
        const MAX_RESULT_BYTES: usize = 64 * 1024;
        const CHECK_SCRIPT_TIMEOUT: Duration = Duration::from_secs(10);
        let wrapped = format!(
            "(async () => {{\n\
             try {{\n\
               const __val = await (async () => {{\n{script}\n}})();\n\
               const __json = JSON.stringify(__val === undefined ? null : __val);\n\
               if (__json !== undefined && new TextEncoder().encode(__json).length > {MAX_RESULT_BYTES}) {{\n\
                 return {{ ok: false, error: 'script result exceeds maximum size of {MAX_RESULT_BYTES} bytes' }};\n\
               }}\n\
               return {{ ok: true, json: __json === undefined ? 'null' : __json }};\n\
             }} catch (__err) {{\n\
               const __msg = (__err && typeof __err === 'object' && (__err.stack || __err.message))\n\
                 ? String(__err.stack || __err.message)\n\
                 : String(__err);\n\
               return {{ ok: false, error: __msg.slice(0, 4096) }};\n\
             }}\n\
             }})()"
        );
        let asked = json!({
            "expression": wrapped,
            "awaitPromise": true,
            "returnByValue": true,
        });
        let answer =
            match tokio::time::timeout(CHECK_SCRIPT_TIMEOUT, self.ask("Runtime.evaluate", asked))
                .await
            {
                Ok(Ok(answer)) => answer,
                Ok(Err(err)) => {
                    return Ok((None, Some(err.chars().take(4096).collect())));
                }
                Err(_) => {
                    return Ok((
                        None,
                        Some("script timed out before returning a result".to_owned()),
                    ));
                }
            };
        if let Some(exc) = answer.get("exceptionDetails") {
            let desc = exc["exception"]["description"]
                .as_str()
                .or_else(|| exc["exception"]["value"].as_str())
                .or_else(|| exc["text"].as_str())
                .unwrap_or("Script threw an error");
            let truncated: String = desc.chars().take(4096).collect();
            return Ok((None, Some(truncated)));
        }
        let outcome = &answer["result"]["value"];
        if outcome["ok"].as_bool() == Some(true) {
            let raw = outcome["json"].as_str().unwrap_or("null");
            if raw.len() > MAX_RESULT_BYTES {
                return Ok((
                    None,
                    Some(format!(
                        "script result exceeds maximum size of {MAX_RESULT_BYTES} bytes"
                    )),
                ));
            }
            match serde_json::from_str::<Value>(raw) {
                Ok(value) => Ok((Some(value), None)),
                Err(err) => Ok((None, Some(format!("invalid JSON from script: {err}")))),
            }
        } else {
            let err = outcome["error"]
                .as_str()
                .unwrap_or("Script threw an error")
                .chars()
                .take(4096)
                .collect();
            Ok((None, Some(err)))
        }
    }

    async fn evaluate(&mut self, script: &str) -> Result<Value, String> {
        self.evaluate_in(None, script).await
    }

    pub async fn evaluate_in(&mut self, of: Option<&Value>, script: &str) -> Result<Value, String> {
        let mut asked = json!({"expression": script, "awaitPromise": true, "returnByValue": true});
        if let Some(context) = of {
            asked["contextId"] = context.clone();
        }
        let mut answer = self.ask("Runtime.evaluate", asked).await?;
        Ok(answer["result"]["value"].take())
    }

    pub async fn ask(&mut self, method: &str, params: Value) -> Result<Value, String> {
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
        if read.map_err(error_string)? == 0 {
            return Err(STOPPED.to_owned());
        }
        bytes.pop();
        let message: Value = serde_json::from_slice(&bytes).map_err(error_string)?;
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
        let clean_url = url.split(['?', '#']).next().unwrap_or(url);
        let is_a_page = paused["resourceType"] == "Document";
        if let Some(mut page) = self.pages.remove(clean_url).filter(|_| is_a_page) {
            page["requestId"] = id.clone();
            self.send("Fetch.fulfillRequest", page).await?;
        } else if let Some(mut asset) = self.assets.get(clean_url).cloned() {
            asset["requestId"] = id.clone();
            self.send("Fetch.fulfillRequest", asset).await?;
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
    use meh_testing::{Requirement, require};

    #[test]
    fn it_looks_for_the_browsers_the_extension_lists() {
        let [chrome] = &BROWSERS[..] else {
            panic!("{:?}", *BROWSERS);
        };
        assert!(!chrome.programs().is_empty() && !chrome.apps().is_empty());
    }

    #[test]
    fn artifact_asset_url_percent_encodes_spaces_and_unicode_segments() {
        assert_eq!(
            artifact_asset_url(ARTIFACT_ORIGIN, "00112233", "lib/my chart.js").unwrap(),
            "http://artifact.meh.localhost/00112233/lib/my%20chart.js"
        );
        assert_eq!(
            artifact_asset_url(ARTIFACT_ORIGIN, "00112233", "café.css").unwrap(),
            "http://artifact.meh.localhost/00112233/caf%C3%A9.css"
        );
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

    async fn drawn(html: &str) -> Drawn {
        let page = Page {
            html: html.to_owned(),
            width: 700,
            is_dark: true,
        };
        let program = installed().await;
        require(Requirement::Chrome(program.as_deref()));
        page.draw_with(&program.unwrap(), DRAWS_WITHIN)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_page_is_pictured_whole_and_says_what_went_wrong() {
        let html = "<!doctype html><style>body { margin: 0 } div { width: 900px; height: 3000px; \
                    background: rgb(1, 2, 3) }</style><div></div><img src='https://example.com/a.png'>\
                    <script>console.log('drew', 2); missing()</script>";
        let drawn = drawn(html).await;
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
        let drawn = drawn(written).await;
        let picture = STANDARD.decode(&drawn.pictures[0]).unwrap();
        let picture = image::load_from_memory(&picture).unwrap().to_rgb8();
        assert_eq!(picture.get_pixel(20, 20).0, [7, 8, 9]);
        assert_eq!(drawn.said, Vec::<String>::new());
        for address in ["https://example.com/", "data:text/html,Hi"] {
            let page = format!("<iframe src='{address}'></iframe>");
            let said = self::drawn(&page).await.said.join("\n");
            assert!(said.contains("frame-src"), "{address}: {said}");
        }
    }

    #[tokio::test]
    async fn it_wears_the_colours_and_keeps_its_margin_when_the_page_resets_its_own() {
        let html = "<style>* { margin: 0; padding: 0 } p { width: 50%; height: 90px; background: var(--news) }\
                    </style><p></p>";
        let drawn = drawn(html).await;
        assert_eq!((drawn.height, drawn.said.len()), (90 + 2 * 12, 0));
        let picture = STANDARD.decode(&drawn.pictures[0]).unwrap();
        let picture = image::load_from_memory(&picture).unwrap().to_rgb8();
        for (at, name) in [(11, "raise"), (12, "news"), (600, "raise")] {
            let [red, green, blue] = picture.get_pixel(at, 20).0;
            let drawn = format!("#{red:02x}{green:02x}{blue:02x}");
            assert_eq!(LOOK["looks"]["dark"]["colours"][name], drawn, "{name}");
        }
    }

    #[tokio::test]
    async fn a_page_keeps_a_ground_of_its_own() {
        let drawn = drawn("<body style='background: rgb(4, 5, 6)'>Hi").await;
        let picture = STANDARD.decode(&drawn.pictures[0]).unwrap();
        let picture = image::load_from_memory(&picture).unwrap().to_rgb8();
        assert_eq!(picture.get_pixel(699, 0).0, [4, 5, 6]);
    }

    #[tokio::test]
    async fn a_browser_that_stops_says_why() {
        let folder = meh_testing::TestDir::new();
        let program = folder.join("chrome");
        meh_testing::write_stub_script(&folder, "chrome", "echo 'no room to draw' >&2");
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

    #[tokio::test]
    async fn a_run_that_is_cancelled_ends_chrome_before_its_folder_goes() {
        let folder = meh_testing::TestDir::new();
        let said = folder.join("said");
        let script = format!(
            "trap '' TERM\necho $$ \"$@\" > '{0}.new' && mv '{0}.new' '{0}'\nwhile :; do sleep 0.1; done",
            said.display()
        );
        meh_testing::write_stub_script(&folder, "chrome", &script);
        let program = folder.join("chrome");
        let run = tokio::spawn(async move {
            let page = Page {
                html: String::new(),
                width: 700,
                is_dark: true,
            };
            page.draw_with(&program, DRAWS_WITHIN).await.is_ok()
        });
        let read = async || std::fs::read_to_string(&said).unwrap_or_default();
        let said = meh_testing::until(read, |said| !said.is_empty()).await;
        let mut words = said.split_whitespace();
        let process = words.next().unwrap().parse().unwrap();
        let process = rustix::process::Pid::from_raw(process).unwrap();
        let profile = words.find_map(|word| word.strip_prefix("--user-data-dir="));
        let profile = Path::new(profile.unwrap());
        assert!(profile.exists());
        run.abort();
        meh_testing::until(async || profile.exists(), |exists| !exists).await;
        assert!(rustix::process::test_kill_process(process).is_err());
    }

    #[test]
    fn what_chrome_keeps_beside_its_profile_goes_with_it() {
        let folder = meh_testing::TestDir::new();
        let beside = folder.join("com.google.Chrome.LoNfM5");
        std::fs::create_dir(&beside).unwrap();
        let profile = Profile(TempDir::new_in(&folder).unwrap());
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

    #[test]
    fn artifact_check_bridge_matches_runtime_api() {
        let files = BTreeMap::from([(
            meh_proto::living_artifact::INDEX_HTML.to_owned(),
            b"<!doctype html><html><head></head><body><h1>Hi</h1></body></html>".to_vec(),
        )]);
        let opts = ArtifactDocumentOptions {
            theme: Theme::Dark,
            platform: Platform::Mobile,
            style: BTreeMap::new(),
            initial_state: json!({"count": 1}),
            state_rev: 0,
            state_schema_version: 1,
            pending: 0,
            has_conflict: false,
            view_state: None,
            check_fixtures: Some(sample_check_fixtures("01ART", "Demo", "thread", "01THR", 1)),
        };
        let (index, _) = prepare_bundle_assets(&files, &opts).unwrap();
        let html = String::from_utf8(index).unwrap();
        assert!(html.contains("get value()"));
        assert!(html.contains("async get()"));
        assert!(html.contains("watch(fn)"));
        assert!(html.contains("change(fn)"));
        assert!(html.contains("openLink(url)"));
        assert!(html.contains("meh.view.set"));
        assert!(html.contains("\"platform\":\"mobile\""));
        assert!(html.contains("sample-project"));
        let csp = bundle_csp(ARTIFACT_ORIGIN, "0123456789abcdef0123456789abcdef");
        assert!(csp.contains("sandbox allow-scripts allow-forms"));
        assert!(csp.contains("'wasm-unsafe-eval'"));
        assert!(csp.contains("media-src data: blob:"));
        let answer = binary_answer_with_csp("application/javascript", &csp, b"export const x = 1;");
        let headers = answer["responseHeaders"].as_array().unwrap();
        assert!(
            headers
                .iter()
                .any(|h| { h["name"] == "Access-Control-Allow-Origin" && h["value"] == "*" })
        );

        let bundle = ArtifactBundlePage {
            artifact_id: "01ART".to_owned(),
            artifact_name: "Demo".to_owned(),
            scope_kind: "thread".to_owned(),
            scope_id: "01THR".to_owned(),
            version: 1,
            files,
            state: json!({}),
            width: 390,
            is_dark: true,
            is_mobile: true,
            script: None,
        };
        let vars = bundle.style_vars();
        assert!(vars.contains_key("--meh-background"));
        assert!(vars.contains_key("--meh-raised"));
        assert!(vars.contains_key("--meh-needs-you"));
        assert!(vars.contains_key("--meh-font"));
        assert!(vars.contains_key("--meh-mono"));

        let fixtures = sample_check_fixtures(
            &meh_proto::id::LivingArtifactId::made_at(1).to_string(),
            "Demo",
            "thread",
            &meh_proto::id::ThreadId::made_at(2).to_string(),
            1,
        );
        let _: meh_proto::ui::artifact::ArtifactContextView =
            serde_json::from_value(fixtures["context"].clone()).unwrap();
        let _: Vec<meh_proto::ui::artifact::ArtifactDeviceView> =
            serde_json::from_value(fixtures["devices"].clone()).unwrap();
        let _: Vec<meh_proto::ui::artifact::ArtifactProfileView> =
            serde_json::from_value(fixtures["profiles"].clone()).unwrap();
        let _: Vec<meh_proto::ui::artifact::ArtifactProjectView> =
            serde_json::from_value(fixtures["projects"].clone()).unwrap();
        let _: Vec<meh_proto::ui::artifact::ArtifactSpaceView> =
            serde_json::from_value(fixtures["spaces"].clone()).unwrap();
        let _: Vec<meh_proto::ui::artifact::ArtifactThreadView> =
            serde_json::from_value(fixtures["threads"].clone()).unwrap();
        let _: Vec<meh_proto::ui::artifact::ArtifactPrView> =
            serde_json::from_value(fixtures["prs"].clone()).unwrap();
        let _: Vec<meh_proto::ui::artifact::ArtifactSummaryView> =
            serde_json::from_value(fixtures["artifacts"].clone()).unwrap();
        let _: Vec<meh_proto::ui::artifact::ArtifactAutomationView> =
            serde_json::from_value(fixtures["automations"].clone()).unwrap();
    }
}
