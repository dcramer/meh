const BYTES: usize = 64 * 1024;
const WORDS: usize = 4 * 1024;
const DEPTH: usize = 8;

#[derive(Debug)]
pub(super) struct Budget {
    bytes: usize,
    words: usize,
    depth: usize,
    is_spent: bool,
    missed_something: bool,
}

impl Budget {
    pub(super) fn for_one_script() -> Self {
        Self {
            bytes: BYTES,
            words: WORDS,
            depth: DEPTH,
            is_spent: false,
            missed_something: false,
        }
    }

    pub(super) fn is_spent(&self) -> bool {
        self.is_spent
    }

    pub(super) fn misses(&mut self) {
        self.missed_something = true;
    }

    pub(super) fn missed_something(&self) -> bool {
        self.missed_something
    }

    pub(super) fn reads(&mut self, script: &str) -> Option<()> {
        let left = self.bytes.checked_sub(script.len());
        self.bytes = self.unless_spent(left)?;
        Some(())
    }

    pub(super) fn has_a_word(&mut self) -> Option<()> {
        let left = self.words.checked_sub(1);
        self.words = self.unless_spent(left)?;
        Some(())
    }

    pub(super) fn deeper<T>(&mut self, does: impl FnOnce(&mut Self) -> T) -> Option<T> {
        self.enters()?;
        let did = does(self);
        self.leaves();
        Some(did)
    }

    pub(super) fn enters(&mut self) -> Option<()> {
        let left = self.depth.checked_sub(1);
        self.depth = self.unless_spent(left)?;
        Some(())
    }

    pub(super) fn leaves(&mut self) {
        self.depth += 1;
    }

    fn unless_spent(&mut self, left: Option<usize>) -> Option<usize> {
        self.is_spent |= left.is_none();
        left.filter(|_| !self.is_spent)
    }
}
