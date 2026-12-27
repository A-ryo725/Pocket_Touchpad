//! H.264 by whichever encoder Windows has: the GPU's first, else Microsoft's.

use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};

use windows::core::{Interface, Result, GUID};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VARIANT;

use super::gpu::{Gpu, Reader};

/// An encoder that needs longer hands the picture over with the next.
const PATIENCE: Duration = Duration::from_millis(60);
/// In units of 100ns.
const FRAME: i64 = 166_667;

pub struct Encoder {
    transform: IMFTransform,
    settings: Option<ICodecAPI>,
    /// The GPU's, which say when they want or have something.
    events: Option<IMFMediaEventGenerator>,
    wants: u32,
    /// For an encoder that reads from memory.
    reader: Option<Reader>,
    /// What made the transform, and has to end it.
    maker: IMFActivate,
    bits: u32,
    size: (u32, u32),
    time: i64,
}

impl Encoder {
    /// With `software`, the GPU's are passed over.
    pub fn new(gpu: &Gpu, size: (u32, u32), bits: u32, software: bool) -> Result<Self> {
        let mut last = MF_E_TOPO_CODEC_NOT_FOUND.into();
        let hardware = (MFT_ENUM_FLAG_HARDWARE, true);
        let kinds = [hardware, (MFT_ENUM_FLAG_SYNCMFT, false)];
        for (flags, hardware) in kinds.into_iter().skip(usize::from(software)) {
            for candidate in list(flags | MFT_ENUM_FLAG_SORTANDFILTER)? {
                match Self::with(gpu, size, bits, &candidate, hardware) {
                    Ok(encoder) => return Ok(encoder),
                    Err(error) => {
                        // SAFETY: a plain COM call. It may hold one of few places.
                        let _ = unsafe { candidate.ShutdownObject() };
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
        bits: u32,
        maker: &IMFActivate,
        hardware: bool,
    ) -> Result<Self> {
        // SAFETY: plain COM calls on objects made here.
        unsafe {
            let transform: IMFTransform = maker.ActivateObject()?;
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
                set(&CODECAPI_AVEncCommonMaxBitRate, bits.into());
                set(&CODECAPI_AVEncCommonMeanBitRate, bits.into());
                set(&CODECAPI_AVEncMPVDefaultBPictureCount, 0u32.into());
                set(&CODECAPI_AVLowLatencyMode, true.into());
                set(&CODECAPI_AVEncMPVGOPSize, 3600u32.into());
            }
            let output = media_type(size, &MFVideoFormat_H264)?;
            output.SetUINT32(&MF_MT_AVG_BITRATE, bits)?;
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
            let reader = if hardware {
                None
            } else {
                Some(Reader::new(gpu, size)?)
            };
            Ok(Self {
                transform,
                settings,
                events,
                wants: 0,
                reader,
                maker: maker.clone(),
                bits,
                size,
                time: 0,
            })
        }
    }

    /// What to send from now on.
    pub fn set_bits(&mut self, bits: u32) {
        if let (true, Some(settings)) = (bits != self.bits, &self.settings) {
            for id in [
                &CODECAPI_AVEncCommonMaxBitRate,
                &CODECAPI_AVEncCommonMeanBitRate,
            ] {
                // SAFETY: a plain value. Not every encoder takes one at work.
                let _ = unsafe { settings.SetValue(id, &bits.into()) };
            }
        }
        self.bits = bits;
    }

    /// Hands in a picture and returns what is ready, which is normally that one.
    pub fn encode(&mut self, texture: &ID3D11Texture2D, key: bool) -> Result<Vec<Vec<u8>>> {
        let mut ready = Vec::new();
        let begin = Instant::now();
        // SAFETY: plain COM calls on live objects.
        unsafe {
            while self.events.is_some() && self.wants == 0 {
                self.listen(&mut ready)?;
                if begin.elapsed() > Duration::from_secs(1) {
                    return Err(MF_E_NOT_INITIALIZED.into());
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
        let Some(reader) = &self.reader else {
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, texture, 0, false)?;
            let length = buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?;
            buffer.SetCurrentLength(length)?;
            return Ok(buffer);
        };
        let length = reader.length();
        let buffer = MFCreateMemoryBuffer(length as u32)?;
        let mut to = std::ptr::null_mut();
        buffer.Lock(&mut to, None, None)?;
        let read = reader.read(texture, std::slice::from_raw_parts_mut(to, length));
        buffer.Unlock()?;
        read?;
        buffer.SetCurrentLength(length as u32)?;
        Ok(buffer)
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: plain COM calls. Without them a GPU keeps one of the few
        // places it has for encoders taken.
        unsafe {
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            let _ = self.maker.ShutdownObject();
        }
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

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;

    use super::*;

    const SIZE: (u32, u32) = (1920, 1080);

    /// Grey, with a bright bar at `step`.
    fn picture(gpu: &Gpu, step: usize) -> ID3D11Texture2D {
        let (width, height) = (SIZE.0 as usize, SIZE.1 as usize);
        let mut bytes = vec![128; width * height * 3 / 2];
        for row in bytes[..width * height].chunks_exact_mut(width) {
            row[step * 32..][..32].fill(235);
        }
        let bind = D3D11_BIND_SHADER_RESOURCE;
        let texture = gpu
            .texture(SIZE, DXGI_FORMAT_NV12, D3D11_USAGE_DEFAULT, bind, false)
            .unwrap();
        // SAFETY: the bytes fill the texture.
        unsafe {
            let from = bytes.as_ptr().cast();
            gpu.context
                .UpdateSubresource(&texture, 0, None, from, SIZE.0, 0);
        }
        texture
    }

    fn units(bytes: &[u8]) -> Vec<&[u8]> {
        let starts: Vec<_> = (0..bytes.len() - 3)
            .filter(|&i| bytes[i..i + 3] == [0, 0, 1])
            .collect();
        let end = |i: usize| starts.get(i + 1).copied().unwrap_or(bytes.len());
        (0..starts.len())
            .map(|i| &bytes[starts[i] + 3..end(i)])
            .collect()
    }

    /// The type of a slice, which is the second number in it.
    fn slice_type(unit: &[u8]) -> u32 {
        let mut bits = unit[1..]
            .iter()
            .flat_map(|b| (0..8).rev().map(move |i| b >> i & 1));
        let mut number = || {
            let zeros = bits.by_ref().take_while(|&bit| bit == 0).count();
            (0..zeros).fold(1, |n, _| n << 1 | u32::from(bits.next().unwrap())) - 1
        };
        number();
        number() % 5
    }

    #[test]
    fn each_picture_comes_out_at_once_and_a_key_when_asked() {
        super::super::begin();
        let gpu = Gpu::for_tests();
        let mut encoder = Encoder::new(&gpu, SIZE, 10_000_000, true).unwrap();
        for step in 0..30 {
            let key = step == 15;
            encoder.set_bits(if step < 20 { 10_000_000 } else { 2_000_000 });
            let made = encoder.encode(&picture(&gpu, step), key).unwrap();
            assert_eq!(made.len(), 1, "{step}");
            let units = units(&made[0]);
            let kinds: Vec<_> = units.iter().map(|unit| unit[0] & 31).collect();
            for kind in [7, 8, 5] {
                assert_eq!(kinds.contains(&kind), step == 0 || key, "{step} {kinds:?}");
            }
            assert!(!kinds.contains(&12), "{step} {kinds:?}");
            for unit in units.iter().filter(|unit| matches!(unit[0] & 31, 1 | 5)) {
                assert_ne!(slice_type(unit), 1, "{step}: a B slice");
            }
        }
    }

    #[test]
    fn only_filler_is_taken_out() {
        let bytes = [
            0, 0, 0, 1, 9, 16, 0, 0, 1, 12, 255, 128, 0, 0, 0, 1, 0x65, 0, 0, 3, 1,
        ];
        let kept = [0, 0, 0, 1, 9, 16, 0, 0, 0, 1, 0x65, 0, 0, 3, 1];
        assert_eq!(without_filler(&bytes), kept);
        assert!(without_filler(&[]).is_empty());
    }
}
