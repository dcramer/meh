use super::{
    CantDecode, Pixels, Result,
    nv12::{ColorSpace, Nv12Frame},
};
use libloading::{Library, Symbol};
use std::{
    ffi::{CStr, c_char, c_int, c_void},
    ptr::{NonNull, null_mut},
    sync::LazyLock,
};

const VERSIONS: [u32; 5] = [62, 61, 60, 59, 58];
const H264: c_int = 27;
const PLANAR: c_int = 0;
const PLANAR_AND_FULL: c_int = 12;
const FULL: i64 = 2;
const COLORS_OF_601: [i64; 2] = [5, 6];
const NOTHING_YET: c_int = -11;

#[repr(C)]
struct Packet {
    _buffer: *mut c_void,
    _shown_at: i64,
    _decoded_at: i64,
    data: *mut u8,
}

#[repr(C)]
struct Frame {
    data: [*const u8; 8],
    strides: [c_int; 8],
    _more: *mut c_void,
    width: c_int,
    height: c_int,
    _samples: c_int,
    format: c_int,
}

type Context = *mut c_void;

struct Codec {
    find: unsafe extern "C" fn(c_int) -> *const c_void,
    new_context: unsafe extern "C" fn(*const c_void) -> Context,
    free_context: unsafe extern "C" fn(*mut Context),
    open: unsafe extern "C" fn(Context, *const c_void, *mut c_void) -> c_int,
    send: unsafe extern "C" fn(Context, *const Packet) -> c_int,
    receive: unsafe extern "C" fn(Context, *mut Frame) -> c_int,
    new_packet: unsafe extern "C" fn() -> *mut Packet,
    fill_packet: unsafe extern "C" fn(*mut Packet, c_int) -> c_int,
    empty_packet: unsafe extern "C" fn(*mut Packet),
    free_packet: unsafe extern "C" fn(*mut *mut Packet),
    new_frame: unsafe extern "C" fn() -> *mut Frame,
    free_frame: unsafe extern "C" fn(*mut *mut Frame),
    set: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, c_int) -> c_int,
    get: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut i64) -> c_int,
    _library: Library,
}

impl Codec {
    unsafe fn load(library: Library) -> std::result::Result<Self, libloading::Error> {
        unsafe fn its<T: Copy>(
            library: &Library,
            name: &CStr,
        ) -> std::result::Result<T, libloading::Error> {
            let its: Symbol<'_, T> = unsafe { library.get(name.to_bytes_with_nul()) }?;
            Ok(*its)
        }
        unsafe {
            Ok(Self {
                find: its(&library, c"avcodec_find_decoder")?,
                new_context: its(&library, c"avcodec_alloc_context3")?,
                free_context: its(&library, c"avcodec_free_context")?,
                open: its(&library, c"avcodec_open2")?,
                send: its(&library, c"avcodec_send_packet")?,
                receive: its(&library, c"avcodec_receive_frame")?,
                new_packet: its(&library, c"av_packet_alloc")?,
                fill_packet: its(&library, c"av_new_packet")?,
                empty_packet: its(&library, c"av_packet_unref")?,
                free_packet: its(&library, c"av_packet_free")?,
                new_frame: its(&library, c"av_frame_alloc")?,
                free_frame: its(&library, c"av_frame_free")?,
                set: its(&library, c"av_opt_set")?,
                get: its(&library, c"av_opt_get_int")?,
                _library: library,
            })
        }
    }

    fn h264(&self) -> Option<NonNull<c_void>> {
        NonNull::new(unsafe { (self.find)(H264) }.cast_mut())
    }
}

static CODEC: LazyLock<Option<Codec>> = LazyLock::new(|| {
    let all = VERSIONS.into_iter().filter_map(|version| {
        let library = unsafe { Library::new(format!("libavcodec.so.{version}")) }.ok()?;
        unsafe { Codec::load(library) }.ok()
    });
    all.into_iter().find(|codec| codec.h264().is_some())
});

pub fn is_here() -> bool {
    CODEC.is_some()
}

pub struct Decoder {
    codec: &'static Codec,
    context: Context,
    packet: *mut Packet,
    frame: *mut Frame,
}

unsafe impl Send for Decoder {}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            (self.codec.free_frame)(&raw mut self.frame);
            (self.codec.free_packet)(&raw mut self.packet);
            (self.codec.free_context)(&raw mut self.context);
        }
    }
}

fn went(status: c_int, what: &str) -> Result<()> {
    match status {
        0.. => Ok(()),
        status => Err(CantDecode(format!("{what} said {status}"))),
    }
}

impl Decoder {
    pub fn new() -> Result<Self> {
        let codec = CODEC.as_ref();
        let found = codec.and_then(|codec| Some((codec, codec.h264()?)));
        let Some((codec, h264)) = found else {
            return Err(CantDecode("this system has no decoder".to_owned()));
        };
        let h264 = h264.as_ptr().cast_const();
        let its = unsafe {
            Self {
                codec,
                context: (codec.new_context)(h264),
                packet: (codec.new_packet)(),
                frame: (codec.new_frame)(),
            }
        };
        if its.context.is_null() || its.packet.is_null() || its.frame.is_null() {
            return Err(CantDecode("there's no memory for a decoder".to_owned()));
        }
        for (name, value) in [(c"threads", c"1"), (c"flags", c"+low_delay")] {
            let set = unsafe { (codec.set)(its.context, name.as_ptr(), value.as_ptr(), 0) };
            went(set, "a setting")?;
        }
        went(
            unsafe { (codec.open)(its.context, h264, null_mut()) },
            "opening it",
        )?;
        Ok(its)
    }

    pub fn decode(&mut self, frame: &[u8]) -> Result<Option<Pixels>> {
        if frame.is_empty() {
            return Ok(None);
        }
        let size = c_int::try_from(frame.len());
        let size = size.map_err(|_| CantDecode("a frame is too large".to_owned()))?;
        unsafe {
            went((self.codec.fill_packet)(self.packet, size), "a packet")?;
            std::ptr::copy_nonoverlapping(frame.as_ptr(), (*self.packet).data, frame.len());
            let sent = (self.codec.send)(self.context, self.packet);
            (self.codec.empty_packet)(self.packet);
            went(sent, "the decoder")?;
        }
        match unsafe { (self.codec.receive)(self.context, self.frame) } {
            NOTHING_YET => Ok(None),
            status => {
                went(status, "the decoder")?;
                self.pixels().map(Some)
            }
        }
    }

    fn setting(&self, name: &CStr) -> i64 {
        let mut value = 0;
        unsafe { (self.codec.get)(self.context, name.as_ptr(), 0, &raw mut value) };
        value
    }

    fn pixels(&self) -> Result<Pixels> {
        let frame = unsafe { &*self.frame };
        let is_planar = [PLANAR, PLANAR_AND_FULL].contains(&frame.format);
        let strides = frame.strides.map(|stride| usize::try_from(stride).ok());
        let ([Some(stride), Some(of_blue), Some(of_red), ..], true) = (strides, is_planar) else {
            return Err(CantDecode("the decoder has no usual colors".to_owned()));
        };
        let (width, height) = (frame.width as usize, frame.height as usize);
        let rows = height.next_multiple_of(2);
        let part = |at: usize, stride: usize, y: usize, wide: usize| unsafe {
            std::slice::from_raw_parts(frame.data[at].add(y * stride), wide)
        };
        let mut planes = vec![0; stride * (rows + rows / 2)];
        for (y, row) in planes.chunks_exact_mut(stride).take(height).enumerate() {
            row[..width].copy_from_slice(part(0, stride, y, width));
        }
        let half = width.div_ceil(2);
        for (y, row) in planes[stride * rows..].chunks_exact_mut(stride).enumerate() {
            let (blue, red) = (part(1, of_blue, y, half), part(2, of_red, y, half));
            let tints = row.as_chunks_mut::<2>().0.iter_mut();
            for (tint, (blue, red)) in tints.zip(blue.iter().zip(red)) {
                *tint = [*blue, *red];
            }
        }
        let planes_are = Nv12Frame {
            stride,
            rows,
            left: 0,
            top: 0,
            width,
            height,
            colors: ColorSpace {
                is_full: frame.format == PLANAR_AND_FULL || self.setting(c"color_range") == FULL,
                is_601: COLORS_OF_601.contains(&self.setting(c"colorspace")),
            },
        };
        let pixels = planes_are.pixels(&planes);
        pixels.ok_or_else(|| CantDecode("a frame is smaller than it says".to_owned()))
    }
}
