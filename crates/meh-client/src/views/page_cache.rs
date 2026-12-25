use meh_link::api::views::{HtmlPage, Looked, PageFiles};
use std::sync::Mutex;

const MAX_PAGES: usize = 16;

struct CacheEntry {
    from: String,
    hash: String,
    files: PageFiles,
}

static CACHE: Mutex<Vec<CacheEntry>> = Mutex::new(vec![]);

#[derive(Clone, Default)]
pub struct CachedPage(Option<(String, PageFiles)>);

impl CachedPage {
    pub fn from(from: &str) -> Self {
        let cache = CACHE.lock().unwrap();
        let its = cache.iter().find(|its| its.from == from);
        Self(its.map(|its| (its.hash.clone(), its.files.clone())))
    }

    pub fn hash(&self) -> Option<String> {
        self.0.as_ref().map(|(hash, _)| hash.clone())
    }

    pub fn restore_files(self, looked: &mut Looked) {
        let Some(page) = &mut looked.page else {
            return;
        };
        let its = self.0.filter(|(hash, _)| *hash == page.hash);
        page.files = page.files.take().or(its.map(|(_, files)| files));
        cache(&looked.from, page);
    }
}

fn cache(from: &str, page: &HtmlPage) {
    let Some(files) = page.files.clone() else {
        return;
    };
    let mut cache = CACHE.lock().unwrap();
    cache.retain(|its| its.from != from);
    cache.insert(
        0,
        CacheEntry {
            from: from.to_owned(),
            hash: page.hash.clone(),
            files,
        },
    );
    cache.truncate(MAX_PAGES);
}
