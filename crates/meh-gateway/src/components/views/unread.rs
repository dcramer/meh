use super::State;
use crate::{
    Result, Step, View,
    base::{
        Tx,
        db::{Stored, id, those_read},
    },
    shared::sign_ins,
};
use meh_link::{api::News, shared};
use meh_proto::{
    extension::{ExtensionId, PageId, PageOf, SINCE_PAGES, ours_in},
    ui::{PageGlance, PageKey, PageUnread},
};
use std::collections::{BTreeMap, BTreeSet};
use tokio::sync::watch;

pub const PAGE_SEEN: &str = "CREATE TABLE page_seen (
         page_key TEXT PRIMARY KEY,
         seen_latest TEXT NOT NULL
     ) STRICT, WITHOUT ROWID;";

const BACKOFF_BASE_MS: u64 = 60 * 1000;
const BACKOFF_MAX_MS: u64 = 60 * 60 * 1000;

pub(super) type AccountFingerprint = (String, Option<String>, Option<String>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GlancedPage {
    pub glance: PageGlance,
    pub at_ms: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct GlanceBackoff {
    pub failures: u32,
    pub retry_after_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageIdentity {
    pub mark: String,
    pub installation: Option<String>,
    pub drawn_for: Option<String>,
    pub user_id: Option<String>,
    pub who: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenedPlan {
    pub latest_to_save: Option<String>,
    pub clear_boolean: bool,
    pub needs_refresh: bool,
    pub already_refreshing: bool,
}

pub(super) fn load(tx: &Tx) -> Stored<BTreeMap<PageKey, String>> {
    let sql = "SELECT page_key, seen_latest FROM page_seen";
    those_read(tx, "page_seen", sql, [], |(key, seen): (String, String)| {
        Ok((id(&key)?, seen))
    })
}

fn put_seen(tx: &Tx, key: PageKey, seen_latest: &str) -> Stored<()> {
    let sql = "INSERT INTO page_seen (page_key, seen_latest) VALUES (?1, ?2)
               ON CONFLICT (page_key) DO UPDATE SET seen_latest = excluded.seen_latest";
    tx.execute(sql, [key.to_string().as_str(), seen_latest])?;
    Ok(())
}

fn drop_seen(tx: &Tx, key: PageKey) -> Stored<()> {
    tx.execute(
        "DELETE FROM page_seen WHERE page_key = ?1",
        [key.to_string()],
    )?;
    Ok(())
}

pub fn save_seen(step: &mut Step, key: PageKey, latest: String) -> Result<()> {
    put_seen(step.tx(), key, &latest)?;
    step.change(move |state: &mut State| {
        state.seen_latest.insert(key, latest);
    });
    Ok(())
}

fn bump_generation(state: &mut State, key: PageKey) -> u64 {
    state.unread_epoch = state.unread_epoch.wrapping_add(1);
    let next = state.unread_epoch;
    state.page_generation.insert(key, next);
    next
}

pub fn page_generation(view: &View, key: PageKey) -> u64 {
    view.mine::<State>()
        .page_generation
        .get(&key)
        .copied()
        .unwrap_or(0)
}

pub fn subscribe_glances_cancel(view: &View) -> watch::Receiver<u64> {
    view.mine::<State>().glances_cancel.subscribe()
}

#[cfg(test)]
pub fn glances_cancel_receivers(view: &View) -> usize {
    view.mine::<State>().glances_cancel.receiver_count()
}

pub fn cancel_page_glances(view: &mut View) {
    let mine = view.mine_mut::<State>();
    mine.glances_cancel
        .send_modify(|epoch| *epoch = epoch.wrapping_add(1));
    mine.pending_open_refresh.clear();
}

pub fn has_pending_open_refresh(view: &View, key: PageKey) -> bool {
    view.mine::<State>().pending_open_refresh.contains_key(&key)
}

pub fn clear_pending_open_refresh(view: &mut View, key: PageKey, expected_generation: u64) {
    let pending = &mut view.mine_mut::<State>().pending_open_refresh;
    if pending.get(&key) == Some(&expected_generation) {
        pending.remove(&key);
    }
}

pub fn backoff_until(view: &View, key: PageKey, now_ms: u64) -> Option<u64> {
    let its = view.mine::<State>().glance_backoff.get(&key)?;
    (now_ms < its.retry_after_ms).then_some(its.retry_after_ms)
}

pub fn record_glance_failure(view: &mut View, key: PageKey, expected_generation: u64, now_ms: u64) {
    let mine = view.mine_mut::<State>();
    let current = mine.page_generation.get(&key).copied().unwrap_or(0);
    if current != expected_generation {
        return;
    }
    let entry = mine.glance_backoff.entry(key).or_default();
    let shift = entry.failures.min(6);
    let wait = BACKOFF_BASE_MS
        .saturating_mul(1u64 << shift)
        .min(BACKOFF_MAX_MS);
    entry.failures = entry.failures.saturating_add(1);
    entry.retry_after_ms = now_ms.saturating_add(wait);
}

fn evaluate_unread(glanced: &PageGlance, seen_latest: Option<&str>) -> Option<PageUnread> {
    if glanced.unread == Some(false) {
        return None;
    }
    let is_unread = if let Some(latest) = glanced.latest.as_deref() {
        seen_latest != Some(latest)
    } else {
        glanced.unread == Some(true)
    };
    is_unread.then_some(PageUnread { tone: glanced.tone })
}

fn is_declared_page(state: &shared::State, key: PageKey) -> bool {
    let ext = key.extension();
    let Some(kept) = state.extensions.get(ext.as_str()) else {
        return false;
    };
    let Ok(ours) = ours_in(&kept.manifest) else {
        return false;
    };
    let Some(declared) = ours.page_by_id(key.page()) else {
        return false;
    };
    match key {
        PageKey::Account { .. } => declared.of == PageOf::Account,
        PageKey::Project { .. } => declared.of == PageOf::Project,
    }
}

fn is_live_page(state: &shared::State, key: PageKey) -> bool {
    if !is_declared_page(state, key) {
        return false;
    }
    let ext = key.extension();
    if !state.has_on(ext.as_str()) {
        return false;
    }
    match key {
        PageKey::Account { extension, .. } => state.is_signed_in(extension),
        PageKey::Project { project, .. } => state
            .projects
            .get(&project)
            .is_some_and(|its| !its.is_for_chats),
    }
}

fn is_api_19_page(state: &shared::State, key: PageKey) -> bool {
    let ext = key.extension();
    let Some(kept) = state.extensions.get(ext.as_str()) else {
        return false;
    };
    ours_in(&kept.manifest).is_ok_and(|ours| ours.api >= SINCE_PAGES) && is_live_page(state, key)
}

pub fn page_identity(view: &View, key: PageKey) -> Option<PageIdentity> {
    let state = &view.index().state;
    if !is_api_19_page(state, key) {
        return None;
    }
    let kept = state.extensions.get(key.extension().as_str())?;
    match key {
        PageKey::Account { extension, .. } => {
            let drawn_for = state.drawn_for(extension)?;
            let user_id = sign_ins::user_id(view, extension.into());
            let who = sign_ins::of(view, extension.into()).and_then(|its| its.who);
            Some(PageIdentity {
                mark: kept.mark.clone(),
                installation: kept.installation.clone(),
                drawn_for: Some(drawn_for),
                user_id,
                who,
            })
        }
        PageKey::Project { .. } => Some(PageIdentity {
            mark: kept.mark.clone(),
            installation: kept.installation.clone(),
            drawn_for: None,
            user_id: None,
            who: None,
        }),
    }
}

fn account_fingerprint(view: &View, extension: ExtensionId) -> Option<AccountFingerprint> {
    let drawn_for = view.index().state.drawn_for(extension)?;
    let user_id = sign_ins::user_id(view, extension.into());
    let who = sign_ins::of(view, extension.into()).and_then(|its| its.who);
    Some((drawn_for, user_id, who))
}

fn declared_account_keys(state: &shared::State, extension: ExtensionId) -> Vec<PageKey> {
    let Some(kept) = state.extensions.get(extension.as_str()) else {
        return vec![];
    };
    let Ok(ours) = ours_in(&kept.manifest) else {
        return vec![];
    };
    ours.all_pages()
        .filter(|(_, page)| page.of == PageOf::Account)
        .map(|(page, _)| PageKey::Account { extension, page })
        .collect()
}

#[cfg(test)]
pub fn seen_latest(view: &View, key: PageKey) -> Option<String> {
    view.mine::<State>().seen_latest.get(&key).cloned()
}

pub fn show_unread(view: &mut View) {
    let unread = {
        let shared = &view.index().state;
        let mine = view.mine::<State>();
        let mut unread = BTreeMap::new();
        for (&key, glanced) in &mine.glanced {
            if !is_live_page(shared, key) {
                continue;
            }
            let seen = mine.seen_latest.get(&key).map(String::as_str);
            if let Some(mark) = evaluate_unread(&glanced.glance, seen) {
                unread.insert(key, mark);
            }
        }
        unread
    };
    if view.index().pages_unread != unread {
        view.show(News::PagesUnread { unread });
    }
}

pub fn sync_accounts(view: &mut View) {
    let current: BTreeMap<ExtensionId, AccountFingerprint> = view
        .index()
        .state
        .accounts
        .keys()
        .filter_map(|&ext| Some((ext, account_fingerprint(view, ext)?)))
        .collect();
    let changed: BTreeSet<ExtensionId> = {
        let mine = view.mine::<State>();
        let mut changed = BTreeSet::new();
        for (&ext, prev) in &mine.account_sign_ins {
            if current.get(&ext) != Some(prev) {
                changed.insert(ext);
            }
        }
        for &ext in current.keys() {
            if !mine.account_sign_ins.contains_key(&ext) {
                changed.insert(ext);
            }
        }
        changed
    };
    let mut keys = BTreeSet::new();
    for &ext in &changed {
        keys.extend(declared_account_keys(&view.index().state, ext));
    }
    let mine = view.mine_mut::<State>();
    mine.account_sign_ins = current;
    if !changed.is_empty() {
        let tracked = mine
            .glanced
            .keys()
            .chain(mine.seen_latest.keys())
            .chain(mine.page_generation.keys())
            .chain(mine.pending_open_refresh.keys())
            .chain(mine.glance_backoff.keys())
            .filter(|key| {
                matches!(key, PageKey::Account { extension, .. } if changed.contains(extension))
            })
            .copied();
        keys.extend(tracked);
        for key in keys {
            mine.glanced.remove(&key);
            mine.pending_open_refresh.remove(&key);
            mine.glance_backoff.remove(&key);
            bump_generation(mine, key);
        }
    }
}

pub fn record_glance(
    view: &mut View,
    key: PageKey,
    expected_generation: u64,
    glance: Option<PageGlance>,
    at_ms: u64,
) -> bool {
    let mine = view.mine_mut::<State>();
    if mine.pending_open_refresh.contains_key(&key) {
        return false;
    }
    let current = mine.page_generation.get(&key).copied().unwrap_or(0);
    if current != expected_generation {
        return false;
    }
    match glance {
        Some(glance) => drop(mine.glanced.insert(key, GlancedPage { glance, at_ms })),
        None => drop(mine.glanced.remove(&key)),
    }
    mine.glance_backoff.remove(&key);
    bump_generation(mine, key);
    show_unread(view);
    true
}

pub fn clear_absent_glance(view: &mut View, extension: ExtensionId, page: Option<PageId>) {
    let mine = view.mine_mut::<State>();
    let keys: Vec<PageKey> = mine
        .glanced
        .keys()
        .chain(mine.pending_open_refresh.keys())
        .chain(mine.glance_backoff.keys())
        .filter(|key| key.extension() == extension && key.page() == page)
        .copied()
        .collect();
    for key in keys {
        mine.glanced.remove(&key);
        mine.pending_open_refresh.remove(&key);
        mine.glance_backoff.remove(&key);
        bump_generation(mine, key);
    }
    show_unread(view);
}

fn note_no_glance(view: &mut View, mark: String, page: Option<PageId>) {
    view.mine_mut::<State>().no_glance.insert((mark, page));
}

pub fn mark_absent_if_current(
    view: &mut View,
    extension: ExtensionId,
    page: Option<PageId>,
    expected_mark: &str,
    expected_installation: Option<&str>,
) -> bool {
    let is_current = view
        .index()
        .state
        .extensions
        .get(extension.as_str())
        .is_some_and(|kept| {
            kept.mark == expected_mark && kept.installation.as_deref() == expected_installation
        });
    if !is_current {
        return false;
    }
    note_no_glance(view, expected_mark.to_owned(), page);
    clear_absent_glance(view, extension, page);
    true
}

pub fn lacks_glance(view: &View, mark: &str, page: Option<PageId>) -> bool {
    view.mine::<State>()
        .no_glance
        .contains(&(mark.to_owned(), page))
}

pub fn prune_no_glance(view: &mut View) {
    let live_marks: BTreeSet<String> = view
        .index()
        .state
        .extensions
        .values()
        .map(|kept| kept.mark.clone())
        .collect();
    view.mine_mut::<State>()
        .no_glance
        .retain(|(mark, _)| live_marks.contains(mark));
}

pub fn plan_opened(
    view: &View,
    key: PageKey,
    expected_identity: &PageIdentity,
    now_ms: u64,
    stale_before_ms: u64,
) -> Option<OpenedPlan> {
    if page_identity(view, key).as_ref() != Some(expected_identity) {
        return None;
    }
    let mine = view.mine::<State>();
    let glanced = mine.glanced.get(&key);
    let latest = glanced.and_then(|its| its.glance.latest.clone());
    let latest_to_save = latest.filter(|latest| mine.seen_latest.get(&key) != Some(latest));
    let clear_boolean =
        glanced.is_some_and(|its| its.glance.latest.is_none() && its.glance.unread == Some(true));
    let is_stale = glanced.is_none_or(|its| its.at_ms < stale_before_ms);
    let in_backoff = backoff_until(view, key, now_ms).is_some();
    let already_refreshing = mine.pending_open_refresh.contains_key(&key);
    let known_absent = lacks_glance(view, &expected_identity.mark, key.page());
    let needs_refresh = is_stale && !in_backoff && !already_refreshing && !known_absent;
    Some(OpenedPlan {
        latest_to_save,
        clear_boolean,
        needs_refresh,
        already_refreshing,
    })
}

pub fn finish_opened(
    view: &mut View,
    key: PageKey,
    at_ms: u64,
    clear_boolean: bool,
    will_refresh: bool,
    already_refreshing: bool,
) -> u64 {
    let mine = view.mine_mut::<State>();
    if clear_boolean {
        mine.glanced.insert(
            key,
            GlancedPage {
                glance: PageGlance {
                    latest: None,
                    unread: Some(false),
                    tone: None,
                },
                at_ms,
            },
        );
    }
    let generation = if already_refreshing {
        mine.page_generation.get(&key).copied().unwrap_or(0)
    } else {
        let next = bump_generation(mine, key);
        if will_refresh {
            mine.pending_open_refresh.insert(key, next);
        }
        next
    };
    show_unread(view);
    generation
}

pub fn opened_latest_to_save(
    view: &View,
    key: PageKey,
    expected_generation: u64,
    expected_identity: &PageIdentity,
    glance: Option<&PageGlance>,
) -> Option<String> {
    if page_generation(view, key) != expected_generation {
        return None;
    }
    if page_identity(view, key).as_ref() != Some(expected_identity) {
        return None;
    }
    let latest = glance?.latest.as_ref()?;
    (view.mine::<State>().seen_latest.get(&key) != Some(latest)).then(|| latest.clone())
}

pub fn record_opened_glance(
    view: &mut View,
    key: PageKey,
    expected_generation: u64,
    expected_identity: &PageIdentity,
    glance: Option<PageGlance>,
    at_ms: u64,
) -> bool {
    if page_identity(view, key).as_ref() != Some(expected_identity) {
        clear_pending_open_refresh(view, key, expected_generation);
        return false;
    }
    let mine = view.mine_mut::<State>();
    let current = mine.page_generation.get(&key).copied().unwrap_or(0);
    if current != expected_generation {
        if mine.pending_open_refresh.get(&key) == Some(&expected_generation) {
            mine.pending_open_refresh.remove(&key);
        }
        return false;
    }
    let stored = match glance {
        Some(its) if its.latest.is_some() => GlancedPage { glance: its, at_ms },
        _ => GlancedPage {
            glance: PageGlance {
                latest: None,
                unread: Some(false),
                tone: None,
            },
            at_ms,
        },
    };
    mine.glanced.insert(key, stored);
    mine.pending_open_refresh.remove(&key);
    mine.glance_backoff.remove(&key);
    bump_generation(mine, key);
    show_unread(view);
    true
}

pub fn fit(step: &mut Step) -> Result<()> {
    let before_state = &step.index().state;
    let now_state = step.settings();
    let unread_projects = step.unread_projects();
    let unread_extensions = step.unread_extension_ids();
    let unread_accounts = step.unread_accounts();
    let state = step.mine::<State>();
    let is_gone = |key: &PageKey| {
        if let Some(project) = key.project()
            && !now_state.projects.contains_key(&project)
            && !unread_projects.contains(&project)
        {
            return true;
        }
        let ext = key.extension();
        let ext_unread = unread_extensions.contains(ext.as_str());
        if !ext_unread {
            let Some(now_kept) = now_state.extensions.get(ext.as_str()) else {
                return true;
            };
            let before_manifest = before_state
                .extensions
                .get(ext.as_str())
                .map(|kept| kept.manifest.as_ref());
            if before_manifest != Some(now_kept.manifest.as_ref())
                && !is_declared_page(now_state, *key)
            {
                return true;
            }
        }
        if let PageKey::Account { extension, .. } = key
            && !unread_accounts.contains(extension)
            && !ext_unread
        {
            let before_sign_in = before_state.drawn_for(*extension);
            let now_sign_in = now_state.drawn_for(*extension);
            if before_sign_in != now_sign_in {
                return true;
            }
        }
        false
    };
    let mut changed_accounts = BTreeSet::new();
    for ext in before_state
        .accounts
        .keys()
        .chain(now_state.accounts.keys())
    {
        if unread_accounts.contains(ext) || unread_extensions.contains(ext.as_str()) {
            continue;
        }
        if before_state.drawn_for(*ext) != now_state.drawn_for(*ext) {
            changed_accounts.insert(*ext);
        }
    }
    let gone_seen: Vec<PageKey> = state
        .seen_latest
        .keys()
        .filter(|key| is_gone(key))
        .copied()
        .collect();
    for &key in &gone_seen {
        drop_seen(step.tx(), key)?;
    }
    let mut bump_keys: BTreeSet<PageKey> = state
        .glanced
        .keys()
        .chain(state.page_generation.keys())
        .chain(state.pending_open_refresh.keys())
        .chain(state.glance_backoff.keys())
        .filter(|key| is_gone(key))
        .copied()
        .collect();
    for &ext in &changed_accounts {
        bump_keys.extend(declared_account_keys(before_state, ext));
        bump_keys.extend(declared_account_keys(now_state, ext));
    }
    if !gone_seen.is_empty() || !bump_keys.is_empty() {
        step.change(move |state: &mut State| {
            for key in gone_seen {
                state.seen_latest.remove(&key);
            }
            for key in bump_keys {
                state.glanced.remove(&key);
                state.pending_open_refresh.remove(&key);
                state.glance_backoff.remove(&key);
                bump_generation(state, key);
            }
        });
    }
    Ok(())
}
