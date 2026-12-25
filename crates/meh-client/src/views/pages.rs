use meh_link::api::views::{InHtml, Looked, PageFiles};
use std::sync::Mutex;

const MOST: usize = 16;

struct Known {
    from: String,
    hash: String,
    files: PageFiles,
}

static KNOWN: Mutex<Vec<Known>> = Mutex::new(vec![]);

#[derive(Clone, Default)]
pub struct Had(Option<(String, PageFiles)>);

impl Had {
    pub fn from(from: &str) -> Self {
        let known = KNOWN.lock().unwrap();
        let its = known.iter().find(|its| its.from == from);
        Self(its.map(|its| (its.hash.clone(), its.files.clone())))
    }

    pub fn hash(&self) -> Option<String> {
        self.0.as_ref().map(|(hash, _)| hash.clone())
    }

    pub fn fills_in(self, looked: &mut Looked) {
        let Some(page) = &mut looked.page else {
            return;
        };
        let its = self.0.filter(|(hash, _)| *hash == page.hash);
        page.files = page.files.take().or(its.map(|(_, files)| files));
        knows(&looked.from, page);
    }
}

fn knows(from: &str, page: &InHtml) {
    let Some(files) = page.files.clone() else {
        return;
    };
    let mut known = KNOWN.lock().unwrap();
    known.retain(|its| its.from != from);
    known.insert(
        0,
        Known {
            from: from.to_owned(),
            hash: page.hash.clone(),
            files,
        },
    );
    known.truncate(MOST);
}
