use meh_daemon_common::{
    icon_drawing::{Drawn, Found, LARGEST_SVG, LARGEST_UPLOAD, draw_upload},
    packs::stays_inside,
};
use serde::Deserialize;
use std::{
    collections::{BTreeSet, VecDeque},
    fs::{self, File, OpenOptions, read_dir},
    io::Read as _,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const LARGEST_RASTER_ICON: u64 = LARGEST_UPLOAD as u64;
const LARGEST_SVG_ICON: u64 = LARGEST_SVG as u64;
const LARGEST_HTML: u64 = 64 * 1024;
const LARGEST_MANIFEST: u64 = 64 * 1024;
const MOST_WEB_CANDIDATES: usize = 32;
const MOST_LINK_CANDIDATES: usize = 16;
const MOST_NATIVE_CANDIDATES: usize = 16;
const MOST_FALLBACK_CANDIDATES: usize = 24;
const MOST_WEB_DIRS: usize = 96;
const MOST_DISCOVERY_DIRS: usize = 48;
const MOST_WALK_DIRS: usize = 96;
const MOST_CHILDREN: usize = 32;
const MOST_DIR_ENTRIES: usize = 128;
const MOST_HTML_FILES: usize = 16;
const MOST_MANIFEST_FILES: usize = 16;
const MAX_WALK_DEPTH: usize = 4;
const GOOD_SIDE: u32 = 64;

const BASE_WEB_DIRS: &[&str] = &[
    "",
    "public",
    "static",
    "assets",
    "app",
    "src/app",
    "src/assets",
    "src/public",
    "src/static",
    "app/assets",
    "static/app",
    "static/app/images",
    "web/public",
    "web/static",
    "web/assets",
    "web/src/assets",
    "web/site/public",
    "site/public",
    "site/static",
    "site/assets",
    "frontend/public",
    "frontend/static",
    "frontend/assets",
    "frontend/src/assets",
    "client/public",
    "client/static",
    "client/assets",
    "client/src/assets",
    "docs/public",
    "docs/static",
    "docs/assets",
    "resources/public",
    "brand",
    "icons",
    "images",
    "img",
];

const WORKSPACE_ROOTS: &[&str] = &["apps", "packages", "services"];

const WORKSPACE_ASSET_SUBDIRS: &[&str] =
    &["public", "static", "assets", "app", "src/app", "src/assets"];

const ASSET_SUBDIRS: &[&str] = &[
    "icons", "icon", "favicons", "favicon", "images", "img", "assets", "logos", "brand",
];

const IMAGE_NESTED_SUBDIRS: &[&str] = &["icons", "favicons", "logos"];

const EXACT_ICON_FILES: &[&str] = &[
    "favicon.svg",
    "icon.svg",
    "app-icon.svg",
    "apple-touch-icon.png",
    "icon-512.png",
    "icon-512x512.png",
    "icon-192.png",
    "icon-192x192.png",
    "android-chrome-512x512.png",
    "android-chrome-192x192.png",
    "favicon-96x96.png",
    "favicon-64x64.png",
    "icon.png",
    "favicon.png",
    "favicon-32x32.png",
    "favicon.ico",
];

const BASE_HTML_FILES: &[&str] = &[
    "index.html",
    "public/index.html",
    "static/index.html",
    "app/index.html",
    "src/index.html",
    "src/app.html",
    "web/index.html",
    "web/public/index.html",
    "frontend/index.html",
    "frontend/public/index.html",
    "client/index.html",
    "client/public/index.html",
    "site/index.html",
    "docs/index.html",
];

const MANIFEST_NAMES: &[&str] = &["manifest.webmanifest", "site.webmanifest", "manifest.json"];

const BASE_MANIFEST_DIRS: &[&str] = &[
    "",
    "public",
    "static",
    "app",
    "src/app",
    "web/public",
    "web/static",
    "web/site/public",
    "site/public",
    "frontend/public",
    "client/public",
    "docs/public",
];

const NATIVE_FILES: &[&str] = &[
    "src-tauri/icons/128x128.png",
    "src-tauri/icons/128x128@2x.png",
    "src-tauri/icons/icon.png",
    "src-tauri/icons/icon.svg",
    "icons/128.png",
    "icons/icon.png",
    "icons/app.png",
    "build/icon.png",
    "build/icon.svg",
    "resources/icon.png",
    "resources/icon.svg",
    "brand/ios/icon.png",
    "android/app/src/main/res/mipmap-xxxhdpi/ic_launcher.png",
    "android/app/src/main/res/mipmap-xxxhdpi/ic_launcher.webp",
    "android/app/src/main/res/mipmap-xxhdpi/ic_launcher.png",
    "android/app/src/main/res/mipmap-xxhdpi/ic_launcher.webp",
    "android/app/src/main/res/mipmap-xhdpi/ic_launcher.png",
    "android/app/src/main/res/mipmap-xhdpi/ic_launcher.webp",
    "android/app/src/main/res/mipmap-hdpi/ic_launcher.png",
    "android/app/src/main/res/mipmap-hdpi/ic_launcher.webp",
    "apps/android/app/src/main/res/mipmap-xxxhdpi/ic_launcher.png",
    "apps/android/app/src/main/res/mipmap-xxxhdpi/ic_launcher.webp",
    "apps/android/app/src/main/res/mipmap-xxhdpi/ic_launcher.png",
    "apps/android/app/src/main/res/mipmap-xxhdpi/ic_launcher.webp",
];

const SKIP_WALK_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "vendor",
    "third_party",
    "third-party",
    "deps",
    "pods",
    "carthage",
    "deriveddata",
    "venv",
    "__pycache__",
    "coverage",
    "tmp",
    "temp",
    "fixtures",
    "__fixtures__",
    "testdata",
    "test",
    "tests",
    "__tests__",
    "spec",
    "specs",
    "e2e",
    "stories",
    "storybook",
    "migrations",
    "locales",
    "i18n",
    "fonts",
];

const GENERIC_REPO_TOKENS: &[&str] = &[
    "app", "apps", "web", "api", "cli", "src", "dev", "main", "test", "tests", "repo", "project",
    "code", "github", "git", "core", "pkg", "lib", "docs", "site",
];

#[derive(Debug)]
pub enum RepoIconSearch {
    Found(Drawn),
    NotFound,
    TimedOut,
}

pub fn search_in_repo(root: &Path, within: Duration) -> RepoIconSearch {
    let Some(mut scanner) = RepoScanner::new(root, within) else {
        return RepoIconSearch::NotFound;
    };
    match scanner.run() {
        Some(drawn) => RepoIconSearch::Found(drawn),
        None if scanner.expired() => RepoIconSearch::TimedOut,
        None => RepoIconSearch::NotFound,
    }
}

struct RepoScanner<'a> {
    root: &'a Path,
    canonical_root: PathBuf,
    deadline: Instant,
    tried: BTreeSet<PathBuf>,
    repo_tokens: Vec<String>,
}

impl<'a> RepoScanner<'a> {
    fn new(root: &'a Path, within: Duration) -> Option<Self> {
        let canonical_root = fs::canonicalize(root).ok()?;
        let repo_tokens = root
            .file_name()
            .and_then(|name| name.to_str())
            .map(name_tokens)
            .unwrap_or_default();
        Some(Self {
            root,
            canonical_root,
            deadline: Instant::now() + within,
            tried: BTreeSet::new(),
            repo_tokens,
        })
    }

    fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }

    fn run(&mut self) -> Option<Drawn> {
        let mut best: Option<Found> = None;

        let mut web_dir_budget = MOST_WEB_DIRS;
        let web_dirs = self.existing_web_dirs(&mut web_dir_budget);
        let (strong_web, fallback_web) = self.scan_asset_dirs(&web_dirs, &mut web_dir_budget);
        self.try_candidates(strong_web, MOST_WEB_CANDIDATES, &mut best);
        if is_good(&best) || self.expired() {
            return best.map(|found| found.drawn);
        }

        let mut discovery_dir_budget = MOST_DISCOVERY_DIRS;
        let html_and_manifest = self.html_and_manifest_candidates(&mut discovery_dir_budget);
        self.try_candidates(html_and_manifest, MOST_LINK_CANDIDATES, &mut best);
        if is_good(&best) || self.expired() {
            return best.map(|found| found.drawn);
        }

        let native = self.native_candidates(&mut discovery_dir_budget);
        self.try_candidates(native, MOST_NATIVE_CANDIDATES, &mut best);
        if best.is_some() || self.expired() {
            return best.map(|found| found.drawn);
        }

        self.try_candidates(fallback_web, MOST_FALLBACK_CANDIDATES, &mut best);
        if is_good(&best) || self.expired() {
            return best.map(|found| found.drawn);
        }

        let walked = self.walk_fallback_candidates(MOST_WALK_DIRS);
        self.try_candidates(walked, MOST_FALLBACK_CANDIDATES, &mut best);
        best.map(|found| found.drawn)
    }

    fn try_candidates(&mut self, paths: Vec<String>, mut budget: usize, best: &mut Option<Found>) {
        for path in paths {
            if budget == 0 || self.expired() {
                break;
            }
            let Some(place) = self.resolve_file(&path) else {
                continue;
            };
            if !self.tried.insert(place.clone()) {
                continue;
            }
            budget -= 1;
            let limit = if path.to_ascii_lowercase().ends_with(".svg") {
                LARGEST_SVG_ICON
            } else {
                LARGEST_RASTER_ICON
            };
            let Some(bytes) = read_regular(&place, limit) else {
                continue;
            };
            let Ok(found) = draw_upload(&bytes) else {
                continue;
            };
            let is_better = best.as_ref().is_none_or(|cur| found.side > cur.side);
            if is_better {
                *best = Some(found);
            }
            if is_good(best) {
                break;
            }
        }
    }

    fn existing_web_dirs(&mut self, dir_budget: &mut usize) -> Vec<String> {
        let mut bases: Vec<String> = BASE_WEB_DIRS.iter().map(|d| (*d).to_owned()).collect();
        for group in WORKSPACE_ROOTS {
            for child in self.child_dirs(group, dir_budget) {
                for sub in WORKSPACE_ASSET_SUBDIRS {
                    bases.push(format!("{group}/{child}/{sub}"));
                }
            }
        }
        for pkg in self.child_dirs("src", dir_budget) {
            bases.push(format!("src/{pkg}/static"));
            bases.push(format!("src/{pkg}/static/{pkg}"));
            bases.push(format!("src/{pkg}/assets"));
            bases.push(format!("src/{pkg}/public"));
        }

        let mut seen = BTreeSet::new();
        let mut dirs = Vec::new();
        let mut push_if_dir = |scanner: &mut Self, rel: String| {
            if seen.insert(rel.clone()) && scanner.resolve_dir(&rel).is_some() {
                dirs.push(rel);
                true
            } else {
                false
            }
        };

        for base in bases {
            if self.expired() {
                break;
            }
            if !push_if_dir(self, base.clone()) || base.is_empty() {
                continue;
            }
            for sub in ASSET_SUBDIRS {
                let child = format!("{base}/{sub}");
                if push_if_dir(self, child.clone()) && matches!(*sub, "images" | "img" | "assets") {
                    for nested in IMAGE_NESTED_SUBDIRS {
                        push_if_dir(self, format!("{child}/{nested}"));
                    }
                }
            }
        }
        dirs
    }

    fn scan_asset_dirs(
        &mut self,
        dirs: &[String],
        dir_budget: &mut usize,
    ) -> (Vec<String>, Vec<String>) {
        let mut strong: Vec<(usize, u8, String)> = Vec::new();
        let mut fallback: Vec<(u8, usize, String)> = Vec::new();
        let mut queued = BTreeSet::new();

        for (dir_order, dir) in dirs.iter().enumerate() {
            if self.expired() || *dir_budget == 0 {
                break;
            }
            let (files, truncated) = self.child_files(dir, dir_budget);
            for name in files {
                let Some(rank) = classify_icon_file(&name, &self.repo_tokens) else {
                    continue;
                };
                let rel = join_rel(dir, &name);
                if !queued.insert(rel.clone()) {
                    continue;
                }
                if rank <= 2 {
                    strong.push((dir_order, rank, rel));
                } else {
                    fallback.push((rank, dir_order, rel));
                }
            }
            if truncated {
                for exact in EXACT_ICON_FILES {
                    let rel = join_rel(dir, exact);
                    if queued.insert(rel.clone())
                        && let Some(rank) = classify_icon_file(exact, &self.repo_tokens)
                    {
                        strong.push((dir_order, rank, rel));
                    }
                }
            }
        }

        strong.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
        fallback.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
        (
            strong.into_iter().map(|(_, _, path)| path).collect(),
            fallback.into_iter().map(|(_, _, path)| path).collect(),
        )
    }

    fn html_and_manifest_candidates(&mut self, dir_budget: &mut usize) -> Vec<String> {
        let mut html_paths: Vec<String> = BASE_HTML_FILES.iter().map(|p| (*p).to_owned()).collect();
        let mut manifest_paths: Vec<String> = Vec::new();
        for dir in BASE_MANIFEST_DIRS {
            for name in MANIFEST_NAMES {
                manifest_paths.push(join_rel(dir, name));
            }
        }
        for group in WORKSPACE_ROOTS {
            for child in self.child_dirs(group, dir_budget) {
                html_paths.push(format!("{group}/{child}/index.html"));
                html_paths.push(format!("{group}/{child}/public/index.html"));
                html_paths.push(format!("{group}/{child}/src/app.html"));
                for sub in ["", "public", "static", "app", "src/app"] {
                    let dir = if sub.is_empty() {
                        format!("{group}/{child}")
                    } else {
                        format!("{group}/{child}/{sub}")
                    };
                    for name in MANIFEST_NAMES {
                        manifest_paths.push(format!("{dir}/{name}"));
                    }
                }
            }
        }

        let mut out = Vec::new();
        let mut linked_manifests = Vec::new();
        let mut html_read = 0usize;
        for html_path in html_paths {
            if self.expired() || html_read >= MOST_HTML_FILES {
                break;
            }
            let Some(file) = self.resolve_file(&html_path) else {
                continue;
            };
            html_read += 1;
            let Some(bytes) = read_regular(&file, LARGEST_HTML) else {
                continue;
            };
            let html = String::from_utf8_lossy(&bytes);
            let dir = parent_rel(&html_path);
            let links = html_links(&html);
            for href in links.icons {
                out.extend(resolve_local_href(dir, &href));
            }
            for href in links.manifests {
                linked_manifests.extend(resolve_local_href(dir, &href));
            }
        }

        let mut seen_manifests = BTreeSet::new();
        let mut manifests_read = 0usize;
        for manifest_path in linked_manifests.into_iter().chain(manifest_paths) {
            if self.expired() || manifests_read >= MOST_MANIFEST_FILES {
                break;
            }
            if !seen_manifests.insert(manifest_path.clone()) {
                continue;
            }
            let Some(file) = self.resolve_file(&manifest_path) else {
                continue;
            };
            manifests_read += 1;
            let Some(bytes) = read_regular(&file, LARGEST_MANIFEST) else {
                continue;
            };
            let dir = parent_rel(&manifest_path);
            for src in manifest_icon_srcs(&bytes) {
                out.extend(resolve_local_href(dir, &src));
            }
        }

        out
    }

    fn native_candidates(&mut self, dir_budget: &mut usize) -> Vec<String> {
        let mut out: Vec<String> = NATIVE_FILES.iter().map(|p| (*p).to_owned()).collect();
        for krate in self.child_dirs("crates", dir_budget) {
            out.push(format!("crates/{krate}/icons/128.png"));
            out.push(format!("crates/{krate}/icons/256.png"));
            out.push(format!("crates/{krate}/icons/512.png"));
            out.push(format!("crates/{krate}/icons/icon.png"));
            out.push(format!("crates/{krate}/icons/icon.svg"));
        }
        for app in self.child_dirs("apps", dir_budget) {
            out.push(format!("apps/{app}/src-tauri/icons/128x128.png"));
            out.push(format!("apps/{app}/src-tauri/icons/icon.png"));
        }
        for ios_parent in ["ios", "apps/ios"] {
            for app in self.child_dirs(ios_parent, dir_budget) {
                for assets_sub in [
                    "Assets.xcassets/AppIcon.appiconset",
                    "Resources/Assets.xcassets/AppIcon.appiconset",
                ] {
                    let set_dir = format!("{ios_parent}/{app}/{assets_sub}");
                    let (files, _) = self.child_files(&set_dir, dir_budget);
                    let mut pngs: Vec<String> = files
                        .into_iter()
                        .filter(|name| name.to_ascii_lowercase().ends_with(".png"))
                        .collect();
                    pngs.sort();
                    pngs.reverse();
                    for name in pngs.into_iter().take(4) {
                        out.push(format!("{set_dir}/{name}"));
                    }
                }
            }
        }
        out
    }

    fn walk_fallback_candidates(&mut self, mut walk_budget: usize) -> Vec<String> {
        let mut queue: VecDeque<(String, usize, bool)> = VecDeque::new();
        queue.push_back((String::new(), 0, false));
        let mut found: Vec<(u8, usize, String)> = Vec::new();

        while let Some((dir, depth, in_asset_tree)) = queue.pop_front() {
            if self.expired() || walk_budget == 0 {
                break;
            }
            let Some(resolved) = self.resolve_dir(&dir) else {
                continue;
            };
            walk_budget -= 1;
            let Ok(entries) = read_dir(resolved) else {
                continue;
            };
            let mut subdirs = Vec::new();
            for entry in entries.flatten().take(MOST_DIR_ENTRIES) {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if file_type.is_symlink() {
                    continue;
                }
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if name.starts_with('.') {
                    continue;
                }
                let rel = join_rel(&dir, &name);
                if file_type.is_file() {
                    if let Some(rank) = classify_icon_file(&name, &self.repo_tokens)
                        && (rank <= 4 || in_asset_tree)
                    {
                        found.push((rank, depth, rel));
                    }
                } else if file_type.is_dir() {
                    let lower = name.to_ascii_lowercase();
                    if SKIP_WALK_DIRS.contains(&lower.as_str()) {
                        continue;
                    }
                    let is_asset_dir = is_asset_dir_name(&lower);
                    let max_depth = if in_asset_tree || is_asset_dir {
                        MAX_WALK_DEPTH + 1
                    } else {
                        MAX_WALK_DEPTH
                    };
                    if depth < max_depth {
                        subdirs.push((
                            !is_asset_dir,
                            rel,
                            depth + 1,
                            in_asset_tree || is_asset_dir,
                        ));
                    }
                }
            }
            subdirs.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
            for (_, rel, next_depth, next_asset) in subdirs.into_iter().take(MOST_CHILDREN) {
                queue.push_back((rel, next_depth, next_asset));
            }
        }

        found.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
        found.into_iter().map(|(_, _, path)| path).collect()
    }

    fn child_dirs(&mut self, parent: &str, dir_budget: &mut usize) -> Vec<String> {
        if *dir_budget == 0 || self.expired() {
            return vec![];
        }
        let Some(dir) = self.resolve_dir(parent) else {
            return vec![];
        };
        *dir_budget -= 1;
        let Ok(entries) = read_dir(dir) else {
            return vec![];
        };
        let mut names = Vec::new();
        for entry in entries.flatten().take(MOST_DIR_ENTRIES) {
            if entry
                .file_type()
                .is_ok_and(|t| t.is_dir() && !t.is_symlink())
                && let Ok(name) = entry.file_name().into_string()
                && !name.starts_with('.')
            {
                names.push(name);
            }
        }
        names.sort();
        names.truncate(MOST_CHILDREN);
        names
    }

    fn child_files(&mut self, parent: &str, dir_budget: &mut usize) -> (Vec<String>, bool) {
        if *dir_budget == 0 || self.expired() {
            return (vec![], false);
        }
        let Some(dir) = self.resolve_dir(parent) else {
            return (vec![], false);
        };
        *dir_budget -= 1;
        let Ok(entries) = read_dir(dir) else {
            return (vec![], false);
        };
        let mut names = Vec::new();
        let mut truncated = false;
        for (raw_seen, entry) in entries.flatten().enumerate() {
            if raw_seen >= MOST_DIR_ENTRIES {
                truncated = true;
                break;
            }
            if entry
                .file_type()
                .is_ok_and(|t| t.is_file() && !t.is_symlink())
                && let Ok(name) = entry.file_name().into_string()
                && !name.starts_with('.')
            {
                names.push(name);
            }
        }
        names.sort();
        (names, truncated)
    }

    fn resolve_dir(&self, rel: &str) -> Option<PathBuf> {
        if rel.is_empty() {
            return Some(self.canonical_root.clone());
        }
        let (resolved, meta) = self.resolve_inside(rel)?;
        meta.is_dir().then_some(resolved)
    }

    fn resolve_file(&self, rel: &str) -> Option<PathBuf> {
        let (resolved, meta) = self.resolve_inside(rel)?;
        meta.is_file().then_some(resolved)
    }

    fn resolve_inside(&self, rel: &str) -> Option<(PathBuf, fs::Metadata)> {
        if !stays_inside(rel) {
            return None;
        }
        let mut cur = self.root.to_path_buf();
        let mut last_meta = None;
        for part in Path::new(rel).components() {
            cur.push(part);
            let meta = fs::symlink_metadata(&cur).ok()?;
            if meta.file_type().is_symlink() {
                return None;
            }
            last_meta = Some(meta);
        }
        let meta = last_meta?;
        let canonical = fs::canonicalize(&cur).ok()?;
        canonical
            .starts_with(&self.canonical_root)
            .then_some((canonical, meta))
    }
}

fn is_good(best: &Option<Found>) -> bool {
    best.as_ref().is_some_and(|cur| cur.side >= GOOD_SIDE)
}

fn join_rel(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

fn parent_rel(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn is_asset_dir_name(lower: &str) -> bool {
    matches!(
        lower,
        "public"
            | "static"
            | "assets"
            | "images"
            | "img"
            | "icons"
            | "icon"
            | "favicons"
            | "favicon"
            | "logos"
            | "brand"
    )
}

fn name_tokens(name: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let lower = name.to_ascii_lowercase();
    let usable = |part: &str| {
        part.len() >= 3
            && !GENERIC_REPO_TOKENS.contains(&part)
            && !(part.len() >= 7 && part.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    if lower.bytes().all(|b| b.is_ascii_alphanumeric()) && usable(&lower) {
        tokens.push(lower.clone());
    }
    for part in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        if usable(part) && !tokens.iter().any(|t| t == part) {
            tokens.push(part.to_owned());
        }
    }
    tokens
}

fn classify_icon_file(file_name: &str, repo_tokens: &[String]) -> Option<u8> {
    let lower = file_name.to_ascii_lowercase();
    let (stem, ext) = lower.rsplit_once('.')?;
    let is_svg = ext == "svg";
    let is_ico = ext == "ico";
    let is_raster = matches!(ext, "png" | "webp" | "jpg" | "jpeg");
    if !is_svg && !is_ico && !is_raster {
        return None;
    }

    if is_svg && matches!(stem, "favicon" | "icon" | "app-icon" | "appicon") {
        return Some(0);
    }

    if is_raster {
        if stem == "apple-touch-icon"
            || stem == "apple-touch-icon-precomposed"
            || is_sized_prefix(stem, "apple-touch-icon-")
            || is_sized_prefix(stem, "android-chrome-")
            || is_large_sized_prefix(stem, "icon-")
            || is_large_sized_prefix(stem, "favicon-")
            || matches!(stem, "app-icon" | "appicon")
        {
            return Some(1);
        }
        if matches!(stem, "favicon" | "icon")
            || is_sized_prefix(stem, "favicon-")
            || is_sized_prefix(stem, "icon-")
        {
            return Some(2);
        }
    }

    if (is_svg || is_raster) && (stem.ends_with("-favicon") || stem.ends_with("_favicon")) {
        return Some(2);
    }

    if is_ico && matches!(stem, "favicon" | "icon" | "app" | "app-icon") {
        return Some(2);
    }

    if matches_repo_brand(stem, repo_tokens) {
        return Some(if is_svg { 3 } else { 4 });
    }

    if matches!(stem, "logo" | "mark" | "brand") {
        return Some(if is_svg { 5 } else { 6 });
    }

    None
}

fn is_sized_prefix(stem: &str, prefix: &str) -> bool {
    let Some(rest) = stem.strip_prefix(prefix) else {
        return false;
    };
    parse_size_token(rest).is_some()
}

fn is_large_sized_prefix(stem: &str, prefix: &str) -> bool {
    let Some(rest) = stem.strip_prefix(prefix) else {
        return false;
    };
    parse_size_token(rest).is_some_and(|side| side >= GOOD_SIDE)
}

fn parse_size_token(token: &str) -> Option<u32> {
    if let Some((w, h)) = token.split_once('x') {
        let w: u32 = w.parse().ok()?;
        let h: u32 = h.parse().ok()?;
        return (w >= 16 && h >= 16).then_some(w.min(h));
    }
    let side: u32 = token.parse().ok()?;
    (side >= 16).then_some(side)
}

fn matches_repo_brand(stem: &str, repo_tokens: &[String]) -> bool {
    for token in repo_tokens {
        if stem == token {
            return true;
        }
        for sep in ['-', '_'] {
            for kw in ["logo", "icon", "mark", "avatar"] {
                if stem == format!("{kw}{sep}{token}")
                    || stem == format!("{token}{sep}{kw}")
                    || stem.starts_with(&format!("{token}{sep}{kw}{sep}"))
                {
                    return true;
                }
            }
        }
    }
    false
}

fn open_nonblocking(path: &Path) -> Option<File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        let flags = (rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOFOLLOW).bits() as i32;
        OpenOptions::new()
            .read(true)
            .custom_flags(flags)
            .open(path)
            .ok()
    }
    #[cfg(not(unix))]
    {
        let meta = fs::symlink_metadata(path).ok()?;
        if !meta.is_file() || meta.file_type().is_symlink() {
            return None;
        }
        OpenOptions::new().read(true).open(path).ok()
    }
}

fn read_regular(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = open_nonblocking(path)?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

fn resolve_local_href(base_dir: &str, raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.is_empty()
        || trimmed.starts_with("//")
        || trimmed.contains("://")
        || lower.starts_with("data:")
        || lower.starts_with("javascript:")
        || trimmed.starts_with('#')
        || trimmed.contains("{{")
        || trimmed.contains("{%")
        || trimmed.contains("<%")
        || trimmed.contains("${")
    {
        return vec![];
    }
    let Some(clean) = trimmed.split(['?', '#']).next().map(str::trim) else {
        return vec![];
    };
    if clean.is_empty() {
        return vec![];
    }

    let (clean, asset_hint) = if let Some(rest) = clean.strip_prefix("%PUBLIC_URL%/") {
        (rest, Some("public"))
    } else if let Some(rest) = clean.strip_prefix("%sveltekit.assets%/") {
        (rest, Some("static"))
    } else {
        (clean, None)
    };

    let workspace = workspace_root_of(base_dir);
    let mut candidates = Vec::new();
    if let Some(hint) = asset_hint {
        if let Some(ws) = workspace {
            candidates.push(format!("{ws}/{hint}/{clean}"));
        }
        if !base_dir.is_empty() {
            candidates.push(format!("{base_dir}/{clean}"));
        }
        candidates.push(format!("{hint}/{clean}"));
        candidates.push(clean.to_owned());
    } else if let Some(from_root) = clean.strip_prefix('/') {
        if let Some(ws) = workspace {
            candidates.push(format!("{ws}/public/{from_root}"));
            candidates.push(format!("{ws}/static/{from_root}"));
            candidates.push(format!("{ws}/{from_root}"));
        }
        if !base_dir.is_empty() {
            candidates.push(format!("{base_dir}/public/{from_root}"));
            candidates.push(format!("{base_dir}/static/{from_root}"));
            candidates.push(format!("{base_dir}/{from_root}"));
        }
        candidates.push(format!("public/{from_root}"));
        candidates.push(format!("static/{from_root}"));
        candidates.push(from_root.to_owned());
    } else {
        let normalized = clean.trim_start_matches("./");
        if base_dir.is_empty() {
            candidates.push(normalized.to_owned());
            candidates.push(format!("public/{normalized}"));
            candidates.push(format!("static/{normalized}"));
        } else {
            candidates.push(format!("{base_dir}/{normalized}"));
            if let Some(ws) = workspace {
                candidates.push(format!("{ws}/public/{normalized}"));
                candidates.push(format!("{ws}/static/{normalized}"));
            }
            candidates.push(format!("public/{normalized}"));
        }
    }

    let mut seen = BTreeSet::new();
    candidates
        .into_iter()
        .map(|rel| rel.trim_start_matches("./").to_owned())
        .filter(|rel| stays_inside(rel) && seen.insert(rel.clone()))
        .collect()
}

fn workspace_root_of(dir: &str) -> Option<String> {
    let mut parts = dir.split('/');
    let first = parts.next()?;
    let second = parts.next()?;
    WORKSPACE_ROOTS
        .contains(&first)
        .then(|| format!("{first}/{second}"))
}

#[derive(Default)]
struct HtmlLinks {
    icons: Vec<String>,
    manifests: Vec<String>,
}

fn html_links(html: &str) -> HtmlLinks {
    let mut found = HtmlLinks::default();
    let lower = html.to_ascii_lowercase();
    let mut at = 0;
    while at < lower.len() {
        let Some(lt_offset) = lower[at..].find('<') else {
            break;
        };
        let start = at + lt_offset;
        if lower[start..].starts_with("<!--") {
            let Some(comment_end) = lower[start + 4..].find("-->") else {
                break;
            };
            at = start + 4 + comment_end + 3;
            continue;
        }
        if !lower[start..].starts_with("<link")
            || lower
                .as_bytes()
                .get(start + 5)
                .is_some_and(|b| b.is_ascii_alphanumeric())
        {
            at = start + 1;
            continue;
        }
        let Some(end_offset) = html[start..].find('>') else {
            break;
        };
        let tag = &html[start..=start + end_offset];
        at = start + end_offset + 1;
        let Some(rel) = attr_value(tag, "rel") else {
            continue;
        };
        let Some(href) = attr_value(tag, "href") else {
            continue;
        };
        let is_icon = rel.split_ascii_whitespace().any(|w| {
            w.eq_ignore_ascii_case("icon")
                || w.eq_ignore_ascii_case("apple-touch-icon")
                || w.eq_ignore_ascii_case("apple-touch-icon-precomposed")
        });
        let is_manifest = rel
            .split_ascii_whitespace()
            .any(|w| w.eq_ignore_ascii_case("manifest"));
        if is_icon && found.icons.len() < 8 {
            found.icons.push(href);
        } else if is_manifest && found.manifests.len() < 4 {
            found.manifests.push(href);
        }
    }
    found
}

#[derive(Deserialize)]
struct WebManifest {
    #[serde(default)]
    icons: Vec<ManifestIcon>,
}

#[derive(Deserialize)]
struct ManifestIcon {
    src: String,
    #[serde(default)]
    sizes: Option<String>,
    #[serde(default)]
    purpose: Option<String>,
    #[serde(rename = "type", default)]
    kind: Option<String>,
}

fn manifest_icon_srcs(bytes: &[u8]) -> Vec<String> {
    let Ok(manifest) = serde_json::from_slice::<WebManifest>(bytes) else {
        return vec![];
    };
    let mut ranked: Vec<(u8, u32, usize, String)> = manifest
        .icons
        .into_iter()
        .enumerate()
        .filter(|(_, icon)| !icon.src.trim().is_empty())
        .map(|(index, icon)| {
            let purpose = icon.purpose.as_deref().unwrap_or("");
            let is_monochrome = purpose
                .split_ascii_whitespace()
                .any(|w| w.eq_ignore_ascii_case("monochrome"));
            let is_maskable_only = purpose
                .split_ascii_whitespace()
                .any(|w| w.eq_ignore_ascii_case("maskable"))
                && !purpose
                    .split_ascii_whitespace()
                    .any(|w| w.eq_ignore_ascii_case("any"));
            let clean_src = icon
                .src
                .split(['?', '#'])
                .next()
                .unwrap_or(&icon.src)
                .to_ascii_lowercase();
            let is_svg = clean_src.ends_with(".svg")
                || icon
                    .kind
                    .as_deref()
                    .is_some_and(|k| k.to_ascii_lowercase().contains("svg"));
            let size = icon
                .sizes
                .as_deref()
                .and_then(parse_manifest_sizes)
                .unwrap_or(0);
            let group = match (is_monochrome, is_maskable_only, is_svg, size >= GOOD_SIDE) {
                (true, _, _, _) => 4,
                (_, true, _, _) => 3,
                (_, _, true, _) => 0,
                (_, _, false, true) => 1,
                (_, _, false, false) => 2,
            };
            let order_size = if size >= GOOD_SIDE {
                u32::MAX - size.min(512)
            } else {
                u32::MAX - size
            };
            (group, order_size, index, icon.src)
        })
        .collect();
    ranked.sort_by_key(|a| (a.0, a.1, a.2));
    ranked
        .into_iter()
        .take(8)
        .map(|(_, _, _, src)| src)
        .collect()
}

fn parse_manifest_sizes(sizes: &str) -> Option<u32> {
    if sizes
        .split_ascii_whitespace()
        .any(|w| w.eq_ignore_ascii_case("any"))
    {
        return Some(512);
    }
    sizes
        .split_ascii_whitespace()
        .filter_map(parse_size_token)
        .max()
}

fn attr_value(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut pos = 0;
    while let Some(offset) = lower[pos..].find(name) {
        let start = pos + offset;
        let before_ok =
            start == 0 || (!bytes[start - 1].is_ascii_alphanumeric() && bytes[start - 1] != b'-');
        let after = start + name.len();
        pos = after;
        if !before_ok {
            continue;
        }
        let rest = tag[after..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        let value = if let Some(inner) = rest.strip_prefix('"') {
            inner.split('"').next()?
        } else if let Some(inner) = rest.strip_prefix('\'') {
            inner.split('\'').next()?
        } else {
            rest.split(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
                .next()?
        };
        return Some(value.to_owned());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageEncoder as _;
    use meh_daemon_common::temp_dir::TempDir;

    const RED_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="3" y="3" width="18" height="18" rx="4" fill="#dc281e"/></svg>"##;
    const BLUE_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="3" y="3" width="18" height="18" rx="4" fill="#2563eb"/></svg>"##;
    const GREEN_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="3" y="3" width="18" height="18" rx="4" fill="#16a34a"/></svg>"##;

    fn scan(root: &Path) -> Option<Drawn> {
        match search_in_repo(root, Duration::from_secs(2)) {
            RepoIconSearch::Found(drawn) => Some(drawn),
            RepoIconSearch::NotFound | RepoIconSearch::TimedOut => None,
        }
    }

    fn write_png(path: &Path, side: u32, color: [u8; 4]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let img = image::RgbaImage::from_fn(side, side, |x, y| {
            let pad = side / 4;
            if (pad..side - pad).contains(&x) && (pad..side - pad).contains(&y) {
                image::Rgba(color)
            } else {
                image::Rgba([0, 0, 0, 0])
            }
        });
        img.save(path).unwrap();
    }

    #[test]
    fn finds_web_favicon_before_native_icons() {
        let dir = TempDir::new().unwrap();
        fs::create_dir_all(dir.join("public")).unwrap();
        fs::create_dir_all(dir.join("icons")).unwrap();
        fs::write(dir.join("public/favicon.svg"), RED_SVG).unwrap();
        fs::write(dir.join("icons/icon.png"), b"not-a-png").unwrap();
        let found = scan(&dir).unwrap();
        assert!(!found.png.0.is_empty());
    }

    #[test]
    fn finds_html_linked_local_icon_and_ignores_comments_external_or_escaping_hrefs() {
        let dir = TempDir::new().unwrap();
        fs::create_dir_all(dir.join("public/brand")).unwrap();
        fs::write(
            dir.join("index.html"),
            r#"<html><head>
                <!-- <link rel="icon" href="/brand/old.svg"> -->
                <link rel="icon" href="https://example.com/icon.png">
                <link rel="icon" href="../../etc/passwd">
                <link rel="icon" href="/brand/mark.svg?v=2">
            </head></html>"#,
        )
        .unwrap();
        fs::write(dir.join("public/brand/old.svg"), RED_SVG).unwrap();
        fs::write(dir.join("public/brand/mark.svg"), BLUE_SVG).unwrap();
        let found = scan(&dir).unwrap();
        let expected = draw_upload(BLUE_SVG.as_bytes()).unwrap().drawn;
        assert_eq!(found.icon.sum, expected.icon.sum);
    }

    #[test]
    fn finds_mild_style_public_icons_and_app_manifest() {
        let dir = TempDir::new().unwrap();
        fs::create_dir_all(dir.join("public/icons")).unwrap();
        fs::write(dir.join("public/icons/icon.svg"), RED_SVG).unwrap();
        write_png(
            &dir.join("public/icons/icon-192.png"),
            192,
            [20, 120, 220, 255],
        );
        let found = scan(&dir).unwrap();
        let expected = draw_upload(RED_SVG.as_bytes()).unwrap().drawn;
        assert_eq!(found.icon.sum, expected.icon.sum);

        let manifest_only = TempDir::new().unwrap();
        fs::create_dir_all(manifest_only.join("app")).unwrap();
        write_png(
            &manifest_only.join("public/pwa/custom-192.png"),
            192,
            [20, 120, 220, 255],
        );
        fs::write(
            manifest_only.join("app/manifest.webmanifest"),
            r#"{
                "name": "Mild",
                "icons": [
                    { "src": "/pwa/custom-192.png", "sizes": "192x192", "type": "image/png", "purpose": "any" }
                ]
            }"#,
        )
        .unwrap();
        assert!(scan(&manifest_only).is_some());
    }

    #[test]
    fn finds_sentry_style_static_and_django_package_icons_ignoring_third_party_logos() {
        let outer = TempDir::new().unwrap();
        let repo = outer.join("sentry");
        fs::create_dir_all(repo.join("src/sentry/static/sentry/images/logos")).unwrap();
        fs::create_dir_all(repo.join("static/images")).unwrap();
        write_png(
            &repo.join("src/sentry/static/sentry/images/favicon.png"),
            32,
            [200, 50, 50, 255],
        );
        write_png(
            &repo.join("src/sentry/static/sentry/images/logos/apple-touch-icon.png"),
            128,
            [90, 40, 200, 255],
        );
        fs::write(
            repo.join("src/sentry/static/sentry/images/logos/logo-aws.svg"),
            RED_SVG,
        )
        .unwrap();
        fs::write(repo.join("static/images/logo-codex.svg"), RED_SVG).unwrap();

        let found = scan(&repo).unwrap();
        let expected_bytes =
            fs::read(repo.join("src/sentry/static/sentry/images/logos/apple-touch-icon.png"))
                .unwrap();
        let expected = draw_upload(&expected_bytes).unwrap().drawn;
        assert_eq!(found.icon.sum, expected.icon.sum);

        let logo_only = outer.join("sentry-brand");
        fs::create_dir_all(logo_only.join("static/images")).unwrap();
        fs::write(logo_only.join("static/images/logo-aws.svg"), RED_SVG).unwrap();
        fs::write(logo_only.join("static/images/logo-sentry.svg"), BLUE_SVG).unwrap();
        let found_logo = scan(&logo_only).unwrap();
        let expected_logo = draw_upload(BLUE_SVG.as_bytes()).unwrap().drawn;
        assert_eq!(found_logo.icon.sum, expected_logo.icon.sum);
    }

    #[test]
    fn finds_junior_style_packages_assets_and_ios_resources_icons() {
        let pkg_public = TempDir::new().unwrap();
        write_png(
            &pkg_public.join("packages/docs/public/favicon.png"),
            96,
            [30, 160, 90, 255],
        );
        assert!(scan(&pkg_public).is_some());

        let pkg_assets = TempDir::new().unwrap();
        write_png(
            &pkg_assets.join("packages/junior-dashboard/src/assets/junior-favicon.png"),
            96,
            [30, 160, 90, 255],
        );
        assert!(scan(&pkg_assets).is_some());

        let ios_nested = TempDir::new().unwrap();
        write_png(
            &ios_nested
                .join("apps/ios/Junior/Resources/Assets.xcassets/AppIcon.appiconset/AppIcon.png"),
            256,
            [220, 120, 30, 255],
        );
        assert!(scan(&ios_nested).is_some());
    }

    #[test]
    fn finds_non_root_asset_dirs_html_manifest_and_bounded_fallback_walk() {
        for rel in [
            "static/app/images/logo.svg",
            "src/assets/icon.svg",
            "app/assets/images/favicon.svg",
            "apps/web/public/favicon.svg",
            "web/static/favicon.svg",
            "priv/static/images/favicon.svg",
        ] {
            let dir = TempDir::new().unwrap();
            let path = dir.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, GREEN_SVG).unwrap();
            assert!(scan(&dir).is_some(), "expected icon at {rel}");
        }

        let via_html_manifest = TempDir::new().unwrap();
        fs::create_dir_all(via_html_manifest.join("apps/web/public/brand")).unwrap();
        fs::write(
            via_html_manifest.join("apps/web/index.html"),
            r#"<html><head><link rel="manifest" href="/site.webmanifest"></head></html>"#,
        )
        .unwrap();
        fs::write(
            via_html_manifest.join("apps/web/public/site.webmanifest"),
            r#"{"icons":[{"src":"/brand/app.svg","sizes":"any","type":"image/svg+xml"}]}"#,
        )
        .unwrap();
        fs::write(
            via_html_manifest.join("apps/web/public/brand/app.svg"),
            BLUE_SVG,
        )
        .unwrap();
        assert!(scan(&via_html_manifest).is_some());
    }

    #[test]
    fn skips_third_party_logos_and_test_or_vendor_directories() {
        let dir = TempDir::new().unwrap();
        fs::create_dir_all(dir.join("static/images")).unwrap();
        fs::create_dir_all(dir.join("node_modules/some-pkg/public")).unwrap();
        fs::create_dir_all(dir.join("tests/fixtures/public")).unwrap();
        fs::write(dir.join("static/images/logo-github.svg"), RED_SVG).unwrap();
        fs::write(
            dir.join("node_modules/some-pkg/public/favicon.svg"),
            RED_SVG,
        )
        .unwrap();
        fs::write(dir.join("tests/fixtures/public/favicon.svg"), RED_SVG).unwrap();
        assert!(scan(&dir).is_none());
    }

    #[test]
    fn root_public_icon_beats_docs_svg_and_large_dirs_still_find_exact_favicons() {
        let dir = TempDir::new().unwrap();
        write_png(
            &dir.join("public/apple-touch-icon.png"),
            180,
            [20, 120, 220, 255],
        );
        fs::create_dir_all(dir.join("docs/public")).unwrap();
        fs::write(dir.join("docs/public/favicon.svg"), RED_SVG).unwrap();
        let found = scan(&dir).unwrap();
        let expected = draw_upload(&fs::read(dir.join("public/apple-touch-icon.png")).unwrap())
            .unwrap()
            .drawn;
        assert_eq!(found.icon.sum, expected.icon.sum);

        let crowded = TempDir::new().unwrap();
        fs::create_dir_all(crowded.join("public/sub")).unwrap();
        fs::write(crowded.join("public/.gitkeep"), b"").unwrap();
        for i in 0..160 {
            fs::write(crowded.join(format!("public/a{i:03}.txt")), b"x").unwrap();
        }
        fs::write(crowded.join("public/favicon.svg"), BLUE_SVG).unwrap();
        assert!(scan(&crowded).is_some());
    }

    #[test]
    fn large_monorepo_dir_count_does_not_starve_native_icons_and_accepts_raster_over_256kb() {
        let dir = TempDir::new().unwrap();
        for i in 0..30 {
            for sub in ["public", "static", "assets", "src/assets"] {
                fs::create_dir_all(dir.join(format!("packages/p{i:02}/{sub}/images"))).unwrap();
            }
        }
        let img = image::RgbaImage::from_fn(300, 300, |x, y| {
            let shade = ((x + y) / 4) as u8;
            image::Rgba([40u8.saturating_add(shade), 100, 210, 255])
        });
        let icon_path = dir.join("crates/my-app/icons/128.png");
        fs::create_dir_all(icon_path.parent().unwrap()).unwrap();
        let mut encoded = Vec::new();
        image::codecs::png::PngEncoder::new_with_quality(
            &mut encoded,
            image::codecs::png::CompressionType::Fast,
            image::codecs::png::FilterType::NoFilter,
        )
        .write_image(&img, 300, 300, image::ExtendedColorType::Rgba8)
        .unwrap();
        fs::write(&icon_path, &encoded).unwrap();
        let len = fs::metadata(&icon_path).unwrap().len();
        assert!(
            len > LARGEST_SVG_ICON && len <= LARGEST_RASTER_ICON,
            "expected raster between 256KB and 1MB, got {len}"
        );
        assert!(scan(&dir).is_some());
    }

    #[test]
    fn finds_crate_app_icon_when_no_web_favicon_exists() {
        let dir = TempDir::new().unwrap();
        write_png(
            &dir.join("crates/my-app/icons/128.png"),
            64,
            [40, 120, 220, 255],
        );
        assert!(scan(&dir).is_some());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinks_outside_or_inside_repo_root() {
        let outside = TempDir::new().unwrap();
        let secret = outside.join("secret.svg");
        fs::write(&secret, RED_SVG).unwrap();

        let repo = TempDir::new().unwrap();
        std::os::unix::fs::symlink(&secret, repo.join("favicon.svg")).unwrap();
        assert!(scan(&repo).is_none());

        let internal_repo = TempDir::new().unwrap();
        fs::create_dir_all(internal_repo.join("real")).unwrap();
        fs::write(internal_repo.join("real/graphic.svg"), RED_SVG).unwrap();
        std::os::unix::fs::symlink(
            internal_repo.join("real/graphic.svg"),
            internal_repo.join("favicon.svg"),
        )
        .unwrap();
        assert!(scan(&internal_repo).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn skips_named_pipe_without_blocking() {
        let repo = TempDir::new().unwrap();
        let pipe = repo.join("favicon.png");
        let status = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap();
        assert!(status.success());
        fs::create_dir_all(repo.join("public")).unwrap();
        fs::write(repo.join("public/favicon.svg"), RED_SVG).unwrap();
        assert!(scan(&repo).is_some());
    }

    #[test]
    fn search_in_repo_distinguishes_timeout_from_not_found() {
        let repo = TempDir::new().unwrap();
        assert!(matches!(
            search_in_repo(&repo, Duration::from_secs(2)),
            RepoIconSearch::NotFound
        ));
        assert!(matches!(
            search_in_repo(&repo, Duration::ZERO),
            RepoIconSearch::TimedOut
        ));
    }
}
