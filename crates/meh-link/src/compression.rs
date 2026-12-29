use flate2::{Compress, Compression, FlushCompress, write::ZlibDecoder};
use std::io::{self, Write as _};

pub const ENCODING: &str = "deflate";

const ROOM_TO_END: usize = 1024;

pub struct DeflateEncoder(Compress);

impl Default for DeflateEncoder {
    fn default() -> Self {
        Self(Compress::new(Compression::fast(), true))
    }
}

impl DeflateEncoder {
    pub fn more(&mut self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        self.all_at_once(bytes, FlushCompress::Sync)
    }

    pub fn ends(&mut self) -> io::Result<Vec<u8>> {
        self.all_at_once(&[], FlushCompress::Finish)
    }

    fn all_at_once(&mut self, bytes: &[u8], flush: FlushCompress) -> io::Result<Vec<u8>> {
        let mut squeezed = Vec::with_capacity(bytes.len() + bytes.len() / 4 + ROOM_TO_END);
        let before = self.0.total_in();
        self.0.compress_vec(bytes, &mut squeezed, flush)?;
        let is_whole = self.0.total_in() - before == bytes.len() as u64;
        match is_whole && squeezed.len() < squeezed.capacity() {
            true => Ok(squeezed),
            false => Err(io::Error::other(
                "a message didn't fit once it was squeezed",
            )),
        }
    }
}

pub struct DeflateDecoder(ZlibDecoder<Vec<u8>>);

impl Default for DeflateDecoder {
    fn default() -> Self {
        Self(ZlibDecoder::new(vec![]))
    }
}

impl DeflateDecoder {
    pub fn more(&mut self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        self.0.write_all(bytes)?;
        self.0.flush()?;
        Ok(std::mem::take(self.0.get_mut()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_list(threads: usize) -> String {
        let listed = |at| format!(r#"{{"thread":"{at}","status":"finished","worker":"atlas"}}"#);
        (0..threads).map(listed).collect()
    }

    #[test]
    fn each_message_can_be_read_as_soon_as_its_there() {
        let (mut squeezes, mut unsqueezes) = (DeflateEncoder::default(), DeflateDecoder::default());
        for said in [
            a_list(20_000),
            ": here\n\n".into(),
            String::new(),
            a_list(3),
        ] {
            let sent = squeezes.more(said.as_bytes()).unwrap();
            assert!(sent.len() < said.len() / 4 + 32, "{}", sent.len());
            assert!(unsqueezes.more(&sent).unwrap() == said.as_bytes());
        }
        let end = squeezes.ends().unwrap();
        assert!(unsqueezes.more(&end).unwrap().is_empty());
    }

    #[test]
    fn messages_of_every_size_come_through_whole_and_at_once() {
        let (mut squeezes, mut unsqueezes) = (DeflateEncoder::default(), DeflateDecoder::default());
        let mut number = 7_u32;
        let sizes = (0..80_000)
            .step_by(997)
            .chain((100_000..700_000).step_by(9_973));
        for size in sizes.chain([5, 200_000, 64]) {
            let random = |_| {
                number = number.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                b'0' + (number >> 24) as u8 % 64
            };
            let said: Vec<u8> = (0..size).map(random).collect();
            let sent = squeezes.more(&said).unwrap();
            let came = sent.chunks(9_000).map(|its| unsqueezes.more(its).unwrap());
            let came = came.collect::<Vec<_>>().concat();
            assert!(came == said, "{} of {size}", came.len());
        }
    }

    #[test]
    fn it_comes_in_whatever_pieces_the_network_makes() {
        let said = a_list(2_000);
        let sent = DeflateEncoder::default().more(said.as_bytes()).unwrap();
        let mut unsqueezes = DeflateDecoder::default();
        let pieces = sent.chunks(7).map(|piece| unsqueezes.more(piece).unwrap());
        assert!(pieces.collect::<Vec<_>>().concat() == said.as_bytes());
    }

    #[test]
    fn what_isnt_squeezed_is_an_error() {
        assert!(DeflateDecoder::default().more(b"data: {}\n\n").is_err());
    }
}
