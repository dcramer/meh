use super::{search, turns};
use crate::migrate::Failure;
use rusqlite::Transaction;

pub fn make(tx: &Transaction) -> std::result::Result<(), Failure> {
    tx.execute_batch(include_str!("smaller.sql"))?;
    search::index_whats_there(tx)?;
    turns::number_whats_there(tx)?;
    Ok(())
}

#[cfg(test)]
mod tests;
