use super::{
    CantDecode, Pixels, Result,
    nv12::{ColorSpace, Nv12Frame},
};
use std::{mem::ManuallyDrop, sync::mpsc, thread};
use windows::{
    Win32::{
        Media::MediaFoundation::{
            CLSID_MSH264DecoderMFT, IMFMediaType, IMFSample, IMFTransform, MF_E_NO_MORE_TYPES,
            MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_LOW_LATENCY,
            MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE,
            MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_SUBTYPE, MF_MT_VIDEO_NOMINAL_RANGE,
            MF_MT_YUV_MATRIX, MF_VERSION, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
            MFMediaType_Video, MFNominalRange_0_255, MFSTARTUP_LITE, MFShutdown, MFStartup,
            MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_OUTPUT_DATA_BUFFER, MFVideoArea,
            MFVideoFormat_H264, MFVideoFormat_NV12, MFVideoTransferMatrix_BT601,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
    },
    core::Error,
};

const FRAME: i64 = 10_000_000 / 30;

pub fn is_here() -> bool {
    true
}

impl From<Error> for CantDecode {
    fn from(error: Error) -> Self {
        Self(error.to_string())
    }
}

type Asked = (Vec<u8>, mpsc::SyncSender<Result<Option<Pixels>>>);

pub struct Decoder(mpsc::Sender<Asked>);

impl Decoder {
    pub fn new() -> Result<Self> {
        let (to, asked) = mpsc::channel::<Asked>();
        let (says, said) = mpsc::sync_channel(1);
        let work = move || match OnThread::new() {
            Ok(mut decoder) => {
                let _ = says.send(Ok(()));
                for (frame, answer) in asked {
                    let _ = answer.send(decoder.decode(&frame));
                }
            }
            Err(error) => {
                let _ = says.send(Err(error));
            }
        };
        let started = thread::Builder::new().name("video".to_owned()).spawn(work);
        started.map_err(|error| CantDecode(error.to_string()))?;
        said.recv().map_err(|_| ended())??;
        Ok(Self(to))
    }

    pub fn decode(&mut self, frame: &[u8]) -> Result<Option<Pixels>> {
        let (answer, answered) = mpsc::sync_channel(1);
        self.0.send((frame.to_vec(), answer)).map_err(|_| ended())?;
        answered.recv().map_err(|_| ended())?
    }
}

fn ended() -> CantDecode {
    CantDecode("the decoder ended".to_owned())
}

struct Library;

impl Library {
    fn new() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        let started = unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) };
        started.inspect_err(|_| unsafe { CoUninitialize() })?;
        Ok(Self)
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

struct OnThread {
    decodes: IMFTransform,
    planes: Option<Nv12Frame>,
    at: i64,
    _library: Library,
}

fn planes(kind: &IMFMediaType) -> Result<Nv12Frame> {
    let size = unsafe { kind.GetUINT64(&MF_MT_FRAME_SIZE) }?;
    let (wide, rows) = ((size >> 32) as usize, (size & u64::from(u32::MAX)) as usize);
    let number = |key| unsafe { kind.GetUINT32(key) }.ok();
    let stride = number(&MF_MT_DEFAULT_STRIDE);
    let mut area = [0; size_of::<MFVideoArea>()];
    let shown = unsafe { kind.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None) };
    let area = shown.is_ok().then(|| {
        let area = unsafe { area.as_ptr().cast::<MFVideoArea>().read_unaligned() };
        let start = |at: i16| usize::try_from(at).unwrap_or(0);
        let side = |of: i32| usize::try_from(of).unwrap_or(0);
        let (left, top) = (start(area.OffsetX.value), start(area.OffsetY.value));
        (left, top, side(area.Area.cx), side(area.Area.cy))
    });
    let (left, top, width, height) = area.unwrap_or((0, 0, wide, rows));
    let is = |key, value: i32| number(key).is_some_and(|its| its.cast_signed() == value);
    Ok(Nv12Frame {
        stride: stride.map_or(wide, |its| its.cast_signed().unsigned_abs() as usize),
        rows,
        left,
        top,
        width,
        height,
        colors: ColorSpace {
            is_full: is(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_0_255.0),
            is_601: is(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT601.0),
        },
    })
}

impl OnThread {
    fn new() -> Result<Self> {
        let library = Library::new()?;
        let decodes: IMFTransform =
            unsafe { CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER) }?;
        unsafe {
            decodes.GetAttributes()?.SetUINT32(&MF_LOW_LATENCY, 1)?;
            let kind = MFCreateMediaType()?;
            kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            kind.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            decodes.SetInputType(0, &kind, 0)?;
        }
        let mut decoder = Self {
            decodes,
            planes: None,
            at: 0,
            _library: library,
        };
        decoder.gives()?;
        unsafe {
            let begins = MFT_MESSAGE_NOTIFY_BEGIN_STREAMING;
            decoder.decodes.ProcessMessage(begins, 0)?;
        }
        Ok(decoder)
    }

    fn gives(&mut self) -> Result<()> {
        for at in 0.. {
            let kind = match unsafe { self.decodes.GetOutputAvailableType(0, at) } {
                Err(error) if error.code() == MF_E_NO_MORE_TYPES => break,
                kind => kind?,
            };
            if unsafe { kind.GetGUID(&MF_MT_SUBTYPE) }? == MFVideoFormat_NV12 {
                unsafe { self.decodes.SetOutputType(0, &kind, 0) }?;
                self.planes = planes(&kind).ok();
                return Ok(());
            }
        }
        Err(CantDecode("the decoder has no usual colors".to_owned()))
    }

    fn decode(&mut self, frame: &[u8]) -> Result<Option<Pixels>> {
        let sample = self.sample(frame)?;
        unsafe { self.decodes.ProcessInput(0, &sample, 0) }?;
        let mut last = None;
        while let Some(pixels) = self.next()? {
            last = Some(pixels);
        }
        Ok(last)
    }

    fn sample(&mut self, frame: &[u8]) -> Result<IMFSample> {
        let length = u32::try_from(frame.len()).map_err(|_| CantDecode("it's too large".into()))?;
        unsafe {
            let buffer = MFCreateMemoryBuffer(length)?;
            let mut to = std::ptr::null_mut();
            buffer.Lock(&raw mut to, None, None)?;
            std::ptr::copy_nonoverlapping(frame.as_ptr(), to, frame.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(length)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(self.at)?;
            sample.SetSampleDuration(FRAME)?;
            self.at += FRAME;
            Ok(sample)
        }
    }

    fn next(&mut self) -> Result<Option<Pixels>> {
        loop {
            let size = unsafe { self.decodes.GetOutputStreamInfo(0) }?.cbSize;
            let sample = unsafe {
                let sample = MFCreateSample()?;
                sample.AddBuffer(&MFCreateMemoryBuffer(size)?)?;
                sample
            };
            let mut out = [MFT_OUTPUT_DATA_BUFFER {
                pSample: ManuallyDrop::new(Some(sample.clone())),
                ..Default::default()
            }];
            let mut status = 0;
            let came = unsafe { self.decodes.ProcessOutput(0, &mut out, &raw mut status) };
            let [out] = out;
            drop(ManuallyDrop::into_inner(out.pSample));
            drop(ManuallyDrop::into_inner(out.pEvents));
            match came {
                Ok(()) => return self.pixels(&sample).map(Some),
                Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.gives()?,
                Err(error) => return Err(error.into()),
            }
        }
    }

    fn pixels(&self, sample: &IMFSample) -> Result<Pixels> {
        let buffer = unsafe { sample.ConvertToContiguousBuffer() }?;
        let (mut from, mut length) = (std::ptr::null_mut(), 0);
        unsafe { buffer.Lock(&raw mut from, None, Some(&raw mut length)) }?;
        let all = unsafe { std::slice::from_raw_parts(from, length as usize) };
        let pixels = self.planes.and_then(|planes| planes.pixels(all));
        unsafe { buffer.Unlock() }?;
        pixels.ok_or_else(|| CantDecode("a frame is smaller than it says".to_owned()))
    }
}
