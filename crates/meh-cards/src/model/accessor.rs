use super::{Accessor, Glb};

const BYTE: u32 = 5120;
const UNSIGNED_BYTE: u32 = 5121;
const SHORT: u32 = 5122;
const UNSIGNED_SHORT: u32 = 5123;
const UNSIGNED_INT: u32 = 5125;
const FLOAT: u32 = 5126;

#[derive(Clone, Copy)]
enum Is {
    Byte,
    UnsignedByte,
    Short,
    UnsignedShort,
    UnsignedInt,
    Float,
}

impl Is {
    fn of(component: u32) -> Option<Self> {
        Some(match component {
            BYTE => Self::Byte,
            UNSIGNED_BYTE => Self::UnsignedByte,
            SHORT => Self::Short,
            UNSIGNED_SHORT => Self::UnsignedShort,
            UNSIGNED_INT => Self::UnsignedInt,
            FLOAT => Self::Float,
            _ => return None,
        })
    }

    fn takes(self) -> usize {
        match self {
            Self::Byte | Self::UnsignedByte => 1,
            Self::Short | Self::UnsignedShort => 2,
            Self::UnsignedInt | Self::Float => 4,
        }
    }

    fn most(self) -> f32 {
        match self {
            Self::Byte => 127.,
            Self::UnsignedByte => 255.,
            Self::Short => 32_767.,
            Self::UnsignedShort => 65_535.,
            Self::UnsignedInt | Self::Float => 1.,
        }
    }
}

pub struct AccessorReader<'a> {
    bytes: &'a [u8],
    is: Is,
    each: usize,
    apart: usize,
    is_normalized: bool,
    pub count: usize,
}

fn each(kind: &str) -> Option<usize> {
    Some(match kind {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        "MAT4" => 16,
        _ => return None,
    })
}

impl<'a> AccessorReader<'a> {
    pub fn of(glb: &Glb<'a>, accessor: usize) -> Option<Self> {
        let Accessor {
            buffer_view,
            byte_offset,
            component_type,
            normalized,
            count,
            kind,
            sparse,
            ..
        } = glb.model.accessors.get(accessor)?;
        if sparse.is_some() {
            return None;
        }
        let (is, each) = (Is::of(*component_type)?, each(kind)?);
        let view = (*buffer_view)?;
        let bytes = glb.view(view)?.get(*byte_offset..)?;
        let whole = is.takes() * each;
        let apart = glb.model.buffer_views[view].byte_stride.unwrap_or(whole);
        let count = usize::try_from(*count).ok()?;
        let ends = count.checked_sub(1)?.checked_mul(apart)?;
        let is_inside = apart >= whole && ends.checked_add(whole)? <= bytes.len();
        is_inside.then_some(Self {
            bytes,
            is,
            each,
            apart,
            is_normalized: *normalized,
            count,
        })
    }

    pub fn has(&self, each: usize) -> bool {
        self.each == each
    }

    fn one(&self, at: usize) -> f32 {
        let its = &self.bytes[at..at + self.is.takes()];
        let number = match (self.is, its) {
            (Is::Byte, [a]) => f32::from(a.cast_signed()),
            (Is::UnsignedByte, [a]) => f32::from(*a),
            (Is::Short, [a, b]) => f32::from(i16::from_le_bytes([*a, *b])),
            (Is::UnsignedShort, [a, b]) => f32::from(u16::from_le_bytes([*a, *b])),
            (Is::Float, [a, b, c, d]) => f32::from_le_bytes([*a, *b, *c, *d]),
            (Is::UnsignedInt, [a, b, c, d]) => u32::from_le_bytes([*a, *b, *c, *d]) as f32,
            _ => 0.,
        };
        match self.is_normalized {
            true => (number / self.is.most()).max(-1.),
            false => number,
        }
    }

    pub fn at<const N: usize>(&self, which: usize) -> [f32; N] {
        if which >= self.count {
            return [1.; N];
        }
        let start = which * self.apart;
        std::array::from_fn(|i| match i < self.each {
            true => self.one(start + i * self.is.takes()),
            false => 1.,
        })
    }

    pub fn index(&self, which: usize) -> usize {
        match self.is {
            _ if which >= self.count => usize::MAX,
            Is::UnsignedInt => {
                let start = which * self.apart;
                let its = self.bytes.get(start..start + 4);
                let its = its.and_then(|its| its.try_into().ok());
                its.map_or(usize::MAX, |its| u32::from_le_bytes(its) as usize)
            }
            _ => self.at::<1>(which)[0] as usize,
        }
    }
}
