//! H.264 by whichever encoder Windows has: the GPU's first, else Microsoft's.

use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::core::{Interface, Result, GUID};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VARIANT;

use super::capture::Gpu;

const BITS_PER_SECOND: u32 = 10_000_000;
/// An encoder that needs longer hands the picture over with the next.
const PATIENCE: Duration = Duration::from_millis(60);
/// In units of 100ns.
const FRAME: i64 = 166_667;

/// The GPU's encoder has failed at work, so Windows' own is next.
static NO_HARDWARE: AtomicBool = AtomicBool::new(false);

pub struct Encoder {
    pub name: String,
    transform: IMFTransform,
    settings: Option<ICodecAPI>,
    /// The GPU's, which say when they want or have something.
    events: Option<IMFMediaEventGenerator>,
    wants: u32,
    /// For an encoder that reads from memory.
    staging: Option<(ID3D11DeviceContext, ID3D11Texture2D)>,
    size: (u32, u32),
    time: i64,
}

impl Encoder {
    pub fn new(gpu: &Gpu, size: (u32, u32)) -> Result<Self> {
        let mut last = windows::core::Error::new(E_FAIL, "H.264のエンコーダーがありません");
        for (flags, hardware) in [
            (MFT_ENUM_FLAG_HARDWARE, true),
            (MFT_ENUM_FLAG_SYNCMFT, false),
        ] {
            if hardware && NO_HARDWARE.load(Ordering::Relaxed) {
                continue;
            }
            for candidate in list(flags | MFT_ENUM_FLAG_SORTANDFILTER)? {
                let name = name(&candidate);
                match Self::with(gpu, size, &candidate, name.clone(), hardware) {
                    Ok(encoder) => return Ok(encoder),
                    Err(error) => {
                        println!("{name} は使えません: {error}");
                        last = error;
                    }
                }
            }
        }
        Err(last)
    }

    fn with(
        gpu: &Gpu,
        size: (u32, u32),
        from: &IMFActivate,
        name: String,
        hardware: bool,
    ) -> Result<Self> {
        // SAFETY: plain COM calls on objects made here.
        unsafe {
            let transform: IMFTransform = from.ActivateObject()?;
            let mut events = None;
            if hardware {
                let attributes = transform.GetAttributes()?;
                attributes.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                let _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
                events = Some(transform.cast()?);
                let (mut token, mut manager) = (0, None);
                MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
                let manager = manager.unwrap();
                manager.ResetDevice(&gpu.device, token)?;
                transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
            }
            let settings: Option<ICodecAPI> = transform.cast().ok();
            if let Some(settings) = &settings {
                // Not every encoder knows every one.
                let set = |id: &GUID, value: VARIANT| {
                    let _ = settings.SetValue(id, &value);
                };
                // Not a constant rate: that pads a still screen with nothing.
                for mode in [
                    eAVEncCommonRateControlMode_LowDelayVBR,
                    eAVEncCommonRateControlMode_PeakConstrainedVBR,
                ] {
                    let value = VARIANT::from(mode.0 as u32);
                    if settings
                        .SetValue(&CODECAPI_AVEncCommonRateControlMode, &value)
                        .is_ok()
                    {
                        break;
                    }
                }
                set(&CODECAPI_AVEncCommonMaxBitRate, BITS_PER_SECOND.into());
                set(&CODECAPI_AVEncCommonMeanBitRate, BITS_PER_SECOND.into());
                set(&CODECAPI_AVEncMPVDefaultBPictureCount, 0u32.into());
                set(&CODECAPI_AVLowLatencyMode, true.into());
                set(&CODECAPI_AVEncMPVGOPSize, 3600u32.into());
            }
            let output = media_type(size, &MFVideoFormat_H264)?;
            output.SetUINT32(&MF_MT_AVG_BITRATE, BITS_PER_SECOND)?;
            output.SetUINT32(
                &MF_MT_MPEG2_PROFILE,
                eAVEncH264VProfile_ConstrainedBase.0 as u32,
            )?;
            if transform.SetOutputType(0, &output, 0).is_err() {
                output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
                transform.SetOutputType(0, &output, 0)?;
            }
            transform.SetInputType(0, &media_type(size, &MFVideoFormat_NV12)?, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            let staging = if hardware {
                None
            } else {
                let texture = gpu.texture(
                    size,
                    DXGI_FORMAT_NV12,
                    D3D11_USAGE_STAGING,
                    D3D11_BIND_FLAG(0),
                    true,
                )?;
                Some((gpu.context.clone(), texture))
            };
            Ok(Self {
                name,
                transform,
                settings,
                events,
                wants: 0,
                staging,
                size,
                time: 0,
            })
        }
    }

    /// Hands in a picture and returns what is ready, which is normally that one.
    pub fn encode(&mut self, texture: &ID3D11Texture2D, key: bool) -> Result<Vec<Vec<u8>>> {
        let done = self.take(texture, key);
        if done.is_err() && self.events.is_some() {
            NO_HARDWARE.store(true, Ordering::Relaxed);
        }
        done
    }

    fn take(&mut self, texture: &ID3D11Texture2D, key: bool) -> Result<Vec<Vec<u8>>> {
        let mut ready = Vec::new();
        let begin = Instant::now();
        // SAFETY: plain COM calls on live objects.
        unsafe {
            while self.events.is_some() && self.wants == 0 {
                self.listen(&mut ready)?;
                if begin.elapsed() > Duration::from_secs(1) {
                    return Err(windows::core::Error::new(
                        E_FAIL,
                        "エンコーダーが応答しません",
                    ));
                }
            }
            if key {
                if let Some(settings) = &self.settings {
                    let _ =
                        settings.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32));
                }
            }
            let sample = MFCreateSample()?;
            sample.AddBuffer(&self.buffer(texture)?)?;
            sample.SetSampleTime(self.time)?;
            sample.SetSampleDuration(FRAME)?;
            self.time += FRAME;
            self.transform.ProcessInput(0, &sample, 0)?;
            if self.events.is_none() {
                while let Some(unit) = self.output()? {
                    ready.push(unit);
                }
                return Ok(ready);
            }
            self.wants -= 1;
            let from = Instant::now();
            while ready.is_empty() && from.elapsed() < PATIENCE {
                self.listen(&mut ready)?;
            }
        }
        Ok(ready)
    }

    /// Takes one event, or waits a moment if there is none.
    unsafe fn listen(&mut self, ready: &mut Vec<Vec<u8>>) -> Result<()> {
        let events = self.events.as_ref().unwrap();
        let event = match events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
            Ok(event) => event,
            Err(error) if error.code() == MF_E_NO_EVENTS_AVAILABLE => {
                std::thread::sleep(Duration::from_millis(1));
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        event.GetStatus()?.ok()?;
        let kind = event.GetType()?;
        if kind == METransformNeedInput.0 as u32 {
            self.wants += 1;
        } else if kind == METransformHaveOutput.0 as u32 {
            ready.extend(self.output()?);
        }
        Ok(())
    }

    unsafe fn output(&self) -> Result<Option<Vec<u8>>> {
        let info = self.transform.GetOutputStreamInfo(0)?;
        let own = info.dwFlags
            & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0)
                as u32
            != 0;
        let sample = if own {
            None
        } else {
            let sample = MFCreateSample()?;
            let size = info.cbSize.max(self.size.0 * self.size.1 * 2);
            sample.AddBuffer(&MFCreateMemoryBuffer(size)?)?;
            Some(sample)
        };
        let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
            pSample: ManuallyDrop::new(sample),
            ..Default::default()
        }];
        let mut status = 0;
        let done = self.transform.ProcessOutput(0, &mut buffers, &mut status);
        let sample = ManuallyDrop::take(&mut buffers[0].pSample);
        ManuallyDrop::drop(&mut buffers[0].pEvents);
        match done {
            Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
            Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                let kind = self.transform.GetOutputAvailableType(0, 0)?;
                self.transform.SetOutputType(0, &kind, 0)?;
                return Ok(None);
            }
            other => other?,
        }
        let Some(sample) = sample else {
            return Ok(None);
        };
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut data, mut length) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut data, None, Some(&mut length))?;
        let mut bytes = std::slice::from_raw_parts(data, length as usize).to_vec();
        buffer.Unlock()?;
        bytes = without_filler(&bytes);
        // Some give the parameter sets apart, once. The tablet needs them with each key picture.
        if has(&bytes, 5) && !has(&bytes, 7) {
            let kind = self.transform.GetOutputCurrentType(0)?;
            let mut header = vec![0; kind.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER)? as usize];
            kind.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut header, None)?;
            header.append(&mut bytes);
            bytes = header;
        }
        Ok(Some(bytes))
    }

    unsafe fn buffer(&self, texture: &ID3D11Texture2D) -> Result<IMFMediaBuffer> {
        let Some((context, staging)) = &self.staging else {
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, texture, 0, false)?;
            let length = buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?;
            buffer.SetCurrentLength(length)?;
            return Ok(buffer);
        };
        let (width, height) = (self.size.0 as usize, self.size.1 as usize);
        let length = width * height * 3 / 2;
        let buffer = MFCreateMemoryBuffer(length as u32)?;
        context.CopyResource(staging, texture);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let mut to = std::ptr::null_mut();
        let locked = buffer.Lock(&mut to, None, None);
        if locked.is_ok() {
            for row in 0..height * 3 / 2 {
                let from = map.pData.cast::<u8>().add(row * map.RowPitch as usize);
                std::ptr::copy_nonoverlapping(from, to.add(row * width), width);
            }
            let _ = buffer.Unlock();
        }
        context.Unmap(staging, 0);
        locked?;
        buffer.SetCurrentLength(length as u32)?;
        Ok(buffer)
    }
}

/// Padding says nothing and would only take up the air.
fn without_filler(bytes: &[u8]) -> Vec<u8> {
    let mut starts: Vec<_> = (0..bytes.len().saturating_sub(3))
        .filter(|&i| bytes[i..i + 3] == [0, 0, 1])
        .collect();
    starts.push(bytes.len());
    let mut kept = Vec::with_capacity(bytes.len());
    for unit in starts.windows(2) {
        if bytes[unit[0] + 3] & 31 != 12 {
            kept.push(0);
            // A zero at the end belongs to the next start code.
            let body = &bytes[unit[0]..unit[1]];
            let end = body.iter().rposition(|&b| b != 0).unwrap_or(0);
            kept.extend_from_slice(&body[..=end]);
        }
    }
    kept
}

/// Whether there is a unit of this type in an Annex B stream.
fn has(bytes: &[u8], kind: u8) -> bool {
    bytes
        .windows(4)
        .any(|w| w[..3] == [0, 0, 1] && w[3] & 31 == kind)
}

fn list(flags: MFT_ENUM_FLAG) -> Result<Vec<IMFActivate>> {
    let kind = |format| MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: format,
    };
    let (mut found, mut count) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0);
    // SAFETY: the list and what is in it become ours, and are released.
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            flags,
            Some(&kind(MFVideoFormat_NV12)),
            Some(&kind(MFVideoFormat_H264)),
            &mut found,
            &mut count,
        )?;
        let all = (0..count as usize)
            .filter_map(|i| found.add(i).read())
            .collect();
        CoTaskMemFree(Some(found.cast_const().cast()));
        Ok(all)
    }
}

fn name(from: &IMFActivate) -> String {
    let mut text = [0; 256];
    // SAFETY: the buffer outlives the call.
    let read = unsafe { from.GetString(&MFT_FRIENDLY_NAME_Attribute, &mut text, None) };
    let end = text.iter().position(|&c| c == 0).unwrap_or(0);
    read.map_or("名前なし".into(), |()| {
        String::from_utf16_lossy(&text[..end])
    })
}

fn media_type((width, height): (u32, u32), format: &GUID) -> Result<IMFMediaType> {
    let pair = |a: u32, b: u32| u64::from(a) << 32 | u64::from(b);
    // SAFETY: plain values.
    unsafe {
        let kind = MFCreateMediaType()?;
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        kind.SetGUID(&MF_MT_SUBTYPE, format)?;
        kind.SetUINT64(&MF_MT_FRAME_SIZE, pair(width, height))?;
        kind.SetUINT64(&MF_MT_FRAME_RATE, pair(60, 1))?;
        kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        kind.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        kind.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        kind.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(kind)
    }
}
