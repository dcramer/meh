use meh_link::api::{
    Index,
    updates::{Of, Stage},
};

pub fn has_updated(index: &Index, of: &Of) -> bool {
    let mut rows = index.underway.iter();
    rows.any(|row| row.of == *of && row.is == Stage::Done)
}
