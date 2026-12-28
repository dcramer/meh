const START: [u8; 3] = [0, 0, 1];
const PARTITION: u8 = 1;
const WHOLE: u8 = 5;
const SEQUENCE: u8 = 7;
const PICTURE: u8 = 8;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct NalUnits {
    pub sequence: Option<Vec<u8>>,
    pub picture: Option<Vec<u8>>,
    pub slices: Vec<u8>,
}

fn split(stream: &[u8]) -> Vec<&[u8]> {
    let starts = stream.windows(START.len()).enumerate();
    let starts = starts.filter(|(_, it)| *it == START).map(|(at, _)| at);
    let starts: Vec<_> = starts.collect();
    let ends = starts.iter().skip(1).copied();
    let ends = ends.chain([stream.len()]);
    let parts = starts.iter().zip(ends);
    let parts = parts.map(|(start, end)| {
        let part = &stream[start + START.len()..end];
        let zeros = part.iter().rev().take_while(|byte| **byte == 0).count();
        &part[..part.len() - zeros]
    });
    parts.filter(|part| !part.is_empty()).collect()
}

impl NalUnits {
    pub fn of(stream: &[u8]) -> Self {
        let mut parts = Self::default();
        for part in split(stream) {
            match part[0] & 0x1f {
                SEQUENCE => parts.sequence = Some(part.to_vec()),
                PICTURE => parts.picture = Some(part.to_vec()),
                PARTITION..=WHOLE => {
                    let length = u32::try_from(part.len()).unwrap_or(u32::MAX);
                    parts.slices.extend(length.to_be_bytes());
                    parts.slices.extend(part);
                }
                _ => {}
            }
        }
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_is_taken_apart_wherever_its_parts_start() {
        let stream = [
            &[0, 0, 0, 1, 0x09, 0x10][..],
            &[0, 0, 0, 1, 0x67, 1, 2],
            &[0, 0, 1, 0x68, 3],
            &[0, 0, 1, 0x65, 0, 0, 3, 1],
            &[0, 0, 0, 1, 0x65, 9],
        ];
        let parts = NalUnits::of(&stream.concat());
        assert_eq!(parts.sequence, Some(vec![0x67, 1, 2]));
        assert_eq!(parts.picture, Some(vec![0x68, 3]));
        let slices = [&[0, 0, 0, 5, 0x65, 0, 0, 3, 1][..], &[0, 0, 0, 2, 0x65, 9]];
        assert_eq!(parts.slices, slices.concat());
        assert_eq!(NalUnits::of(&[]), NalUnits::default());
    }
}
