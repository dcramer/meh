use std::collections::BTreeSet;

pub struct PathQuery(Vec<String>);

impl PathQuery {
    pub const MOST_FOUND: usize = 50;

    pub fn of(typed: &str) -> Self {
        let words = typed.split_whitespace().map(str::to_lowercase);
        Self(words.collect())
    }

    fn fit(&self, path: &str) -> Option<(u8, usize, usize)> {
        let path = path.to_lowercase();
        if !self.0.iter().all(|word| path.contains(word)) {
            return None;
        }
        let last = |path: &str| path.rsplit('/').next().unwrap_or_default().to_owned();
        let (name, word) = (last(&path), last(self.0.last()?));
        let how = match name.find(&word) {
            Some(0) => 0,
            Some(_) => 1,
            None => 2,
        };
        Some((how, name.len(), path.len()))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn best<'a>(
        &self,
        all: impl Iterator<Item = &'a str>,
        is_there: impl Fn(&str) -> bool,
    ) -> Vec<String> {
        let fit = all.filter_map(|path| Some((self.fit(path)?, path)));
        let fit: BTreeSet<_> = fit.collect();
        let there = fit.into_iter().map(|(_, path)| path);
        let there = there.filter(|path| is_there(path));
        there.take(Self::MOST_FOUND).map(str::to_owned).collect()
    }
}
