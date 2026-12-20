use super::{CantDecode, Pixels, Result};

pub const IS_HERE: bool = false;

pub struct Decoder(());

impl Decoder {
    pub fn new() -> Result<Self> {
        Err(CantDecode("this system has no decoder".to_owned()))
    }

    pub fn decode(&mut self, _: &[u8]) -> Result<Option<Pixels>> {
        Ok(None)
    }
}
