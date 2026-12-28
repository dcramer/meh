use super::{CantDecode, Pixels, Result, h264_nal::NalUnits};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString};
use objc2_core_media::{
    CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMTime,
    CMVideoFormatDescriptionCreateFromH264ParameterSets, kCMBlockBufferAssureMemoryNowFlag,
};
use objc2_core_video::{
    CVImageBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelFormatType_32BGRA,
};
use objc2_video_toolbox::{
    VTDecodeFrameFlags, VTDecodeInfoFlags, VTDecompressionOutputCallbackRecord,
    VTDecompressionSession,
};
use std::{
    ffi::c_void,
    ptr::{NonNull, null, null_mut},
};

const LENGTH: i32 = 4;

pub fn is_here() -> bool {
    true
}

struct Session {
    sequence: Vec<u8>,
    picture: Vec<u8>,
    format: CFRetained<CMFormatDescription>,
    decodes: CFRetained<VTDecompressionSession>,
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { self.decodes.invalidate() };
    }
}

#[derive(Default)]
pub struct Decoder(Option<Session>);

unsafe impl Send for Decoder {}

fn went(status: i32, what: &str) -> Result<()> {
    match status {
        0 => Ok(()),
        status => Err(CantDecode(format!("{what} said {status}"))),
    }
}

fn made<T: objc2_core_foundation::Type>(it: *mut T, what: &str) -> Result<CFRetained<T>> {
    let it = NonNull::new(it).ok_or_else(|| CantDecode(format!("{what} gave nothing")))?;
    Ok(unsafe { CFRetained::from_raw(it) })
}

fn copied(buffer: &CVImageBuffer) -> Option<Pixels> {
    let only_reads = CVPixelBufferLockFlags::ReadOnly;
    if unsafe { CVPixelBufferLockBaseAddress(buffer, only_reads) } != 0 {
        return None;
    }
    let (width, height) = (
        CVPixelBufferGetWidth(buffer),
        CVPixelBufferGetHeight(buffer),
    );
    let (stride, from) = (
        CVPixelBufferGetBytesPerRow(buffer),
        CVPixelBufferGetBaseAddress(buffer).cast::<u8>(),
    );
    let mut bgra = Vec::with_capacity(width * height * 4);
    if !from.is_null() {
        for row in 0..height {
            let row = unsafe { std::slice::from_raw_parts(from.add(row * stride), width * 4) };
            bgra.extend_from_slice(row);
        }
    }
    unsafe { CVPixelBufferUnlockBaseAddress(buffer, only_reads) };
    (!bgra.is_empty()).then_some(Pixels {
        bgra,
        width: width as u32,
        height: height as u32,
    })
}

unsafe extern "C-unwind" fn came(
    _: *mut c_void,
    to: *mut c_void,
    status: i32,
    _: VTDecodeInfoFlags,
    buffer: *mut CVImageBuffer,
    _: CMTime,
    _: CMTime,
) {
    let to = unsafe { &mut *to.cast::<Result<Option<Pixels>>>() };
    let buffer = unsafe { buffer.as_ref() };
    *to = went(status, "the decoder").map(|()| buffer.and_then(copied));
}

impl Session {
    fn new(sequence: Vec<u8>, picture: Vec<u8>) -> Result<Self> {
        let [first, second] =
            [&sequence, &picture].map(|it| NonNull::from(it.as_slice()).cast::<u8>());
        let (mut sets, mut sizes) = ([first, second], [sequence.len(), picture.len()]);
        let mut format = null();
        went(
            unsafe {
                CMVideoFormatDescriptionCreateFromH264ParameterSets(
                    None,
                    sets.len(),
                    NonNull::from(&mut sets).cast(),
                    NonNull::from(&mut sizes).cast(),
                    LENGTH,
                    NonNull::from(&mut format),
                )
            },
            "the video's description",
        )?;
        let format = made(format.cast_mut(), "the video's description")?;
        let pixels = CFNumber::new_i32(kCVPixelFormatType_32BGRA.cast_signed());
        let key: &CFString = unsafe { kCVPixelBufferPixelFormatTypeKey };
        let wants = CFDictionary::from_slices(&[key], &[&*pixels]);
        let tells = VTDecompressionOutputCallbackRecord {
            decompressionOutputCallback: Some(came),
            decompressionOutputRefCon: null_mut(),
        };
        let mut decodes = null_mut();
        went(
            unsafe {
                VTDecompressionSession::create(
                    None,
                    &format,
                    None,
                    Some(wants.as_opaque()),
                    &raw const tells,
                    NonNull::from(&mut decodes),
                )
            },
            "a new decoder",
        )?;
        Ok(Self {
            sequence,
            picture,
            format,
            decodes: made(decodes, "a new decoder")?,
        })
    }

    fn decode(&self, slices: &[u8]) -> Result<Option<Pixels>> {
        let mut block = null_mut();
        went(
            unsafe {
                CMBlockBuffer::create_with_memory_block(
                    None,
                    null_mut(),
                    slices.len(),
                    None,
                    null(),
                    0,
                    slices.len(),
                    kCMBlockBufferAssureMemoryNowFlag,
                    NonNull::from(&mut block),
                )
            },
            "a frame's memory",
        )?;
        let block = made(block, "a frame's memory")?;
        let from = NonNull::from(slices).cast();
        went(
            unsafe { CMBlockBuffer::replace_data_bytes(from, &block, 0, slices.len()) },
            "a frame's memory",
        )?;
        let (size, mut sample) = (slices.len(), null_mut());
        went(
            unsafe {
                CMSampleBuffer::create(
                    None,
                    Some(&block),
                    true,
                    None,
                    null_mut(),
                    Some(&self.format),
                    1,
                    0,
                    null(),
                    1,
                    &raw const size,
                    NonNull::from(&mut sample),
                )
            },
            "a frame",
        )?;
        let sample = made(sample, "a frame")?;
        let mut came: Result<Option<Pixels>> = Ok(None);
        let at_once = VTDecodeFrameFlags::empty();
        let to = (&raw mut came).cast();
        let sent = unsafe { self.decodes.decode_frame(&sample, at_once, to, null_mut()) };
        went(sent, "the decoder")?;
        came
    }
}

impl Decoder {
    pub fn new() -> Result<Self> {
        Ok(Self::default())
    }

    pub fn decode(&mut self, frame: &[u8]) -> Result<Option<Pixels>> {
        let NalUnits {
            sequence,
            picture,
            slices,
        } = NalUnits::of(frame);
        if let (Some(sequence), Some(picture)) = (sequence, picture) {
            let is_same = |its: &Session| its.sequence == sequence && its.picture == picture;
            if !self.0.as_ref().is_some_and(is_same) {
                self.0 = None;
                self.0 = Some(Session::new(sequence, picture)?);
            }
        }
        match &self.0 {
            Some(session) if !slices.is_empty() => session.decode(&slices),
            _ => Ok(None),
        }
    }
}
