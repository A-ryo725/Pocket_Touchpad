//! The main screen, from the GPU it hangs on, as NV12 textures.

use std::mem::ManuallyDrop;
use std::time::Duration;

use windows::core::{Interface, Result};
use windows::Win32::Foundation::{E_FAIL, HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

const MAX: (u32, u32) = (1920, 1080);

pub struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    output: Option<IDXGIOutput1>,
}

impl Gpu {
    pub fn of_main_screen() -> Result<Self> {
        // SAFETY: plain COM calls.
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            for i in 0.. {
                let Ok(adapter) = factory.EnumAdapters1(i) else {
                    break;
                };
                for j in 0.. {
                    let Ok(output) = adapter.EnumOutputs(j) else {
                        break;
                    };
                    let at = output.GetDesc()?.DesktopCoordinates;
                    if (at.left, at.top) == (0, 0) {
                        let adapter: IDXGIAdapter = adapter.cast()?;
                        let mut gpu = Self::on(Some(&adapter), D3D_DRIVER_TYPE_UNKNOWN)?;
                        gpu.output = Some(output.cast()?);
                        return Ok(gpu);
                    }
                }
            }
        }
        Err(windows::core::Error::new(
            E_FAIL,
            "メインの画面が見つかりません",
        ))
    }

    pub fn any() -> Result<Self> {
        Self::on(None, D3D_DRIVER_TYPE_HARDWARE).or_else(|_| Self::on(None, D3D_DRIVER_TYPE_WARP))
    }

    fn on(
        adapter: Option<&IDXGIAdapter>,
        kind: windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE,
    ) -> Result<Self> {
        let (mut device, mut context) = (None, None);
        let make = |flags, device: &mut Option<_>, context: &mut Option<_>| {
            // SAFETY: the pointers outlive the call.
            unsafe {
                D3D11CreateDevice(
                    adapter,
                    kind,
                    HMODULE::default(),
                    flags,
                    None,
                    D3D11_SDK_VERSION,
                    Some(device),
                    None,
                    Some(context),
                )
            }
        };
        let plain = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        make(
            plain | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            &mut device,
            &mut context,
        )
        .or_else(|_| make(plain, &mut device, &mut context))?;
        let (device, context): (ID3D11Device, ID3D11DeviceContext) =
            (device.unwrap(), context.unwrap());
        // The encoder uses the device from threads of its own.
        let threads: ID3D11Multithread = context.cast()?;
        // SAFETY: a plain value.
        let _ = unsafe { threads.SetMultithreadProtected(true) };
        Ok(Self {
            device,
            context,
            output: None,
        })
    }

    pub fn texture(
        &self,
        (width, height): (u32, u32),
        format: DXGI_FORMAT,
        usage: D3D11_USAGE,
        bind: D3D11_BIND_FLAG,
        read: bool,
    ) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: usage,
            BindFlags: bind.0 as u32,
            CPUAccessFlags: if read {
                D3D11_CPU_ACCESS_READ.0 as u32
            } else {
                0
            },
            MiscFlags: 0,
        };
        let mut texture = None;
        // SAFETY: the pointers outlive the call.
        unsafe {
            self.device
                .CreateTexture2D(&desc, None, Some(&mut texture))?
        };
        Ok(texture.unwrap())
    }
}

/// Turns BGRA of one size into NV12 of another.
struct Converter {
    context: ID3D11VideoContext,
    processor: ID3D11VideoProcessor,
    input: ID3D11VideoProcessorInputView,
    /// Several, as an encoder may hold on to the last.
    outputs: Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
    next: usize,
}

impl Converter {
    fn new(gpu: &Gpu, source: &ID3D11Texture2D, from: (u32, u32), to: (u32, u32)) -> Result<Self> {
        let device: ID3D11VideoDevice = gpu.device.cast()?;
        let context: ID3D11VideoContext = gpu.context.cast()?;
        let rate = DXGI_RATIONAL {
            Numerator: 60,
            Denominator: 1,
        };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: from.0,
            InputHeight: from.1,
            OutputFrameRate: rate,
            OutputWidth: to.0,
            OutputHeight: to.1,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        // SAFETY: the descriptions outlive the calls, and the views match their textures.
        unsafe {
            let kinds = device.CreateVideoProcessorEnumerator(&content)?;
            let processor = device.CreateVideoProcessor(&kinds, 0)?;
            let mut input = None;
            device.CreateVideoProcessorInputView(
                source,
                &kinds,
                &D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                    FourCC: 0,
                    ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                },
                Some(&mut input),
            )?;
            let mut outputs = Vec::new();
            for _ in 0..4 {
                let texture = gpu.texture(
                    to,
                    DXGI_FORMAT_NV12,
                    D3D11_USAGE_DEFAULT,
                    D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE,
                    false,
                )?;
                let mut view = None;
                device.CreateVideoProcessorOutputView(
                    &texture,
                    &kinds,
                    &D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                        ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                        ..Default::default()
                    },
                    Some(&mut view),
                )?;
                outputs.push((texture, view.unwrap()));
            }
            let whole = |(w, h): (u32, u32)| RECT {
                left: 0,
                top: 0,
                right: w as i32,
                bottom: h as i32,
            };
            context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&whole(from)));
            context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&whole(to)));
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            // Bits: 1 RGB range (0 full), 2 matrix (1 is BT.709), 4 nominal range (1 is 16-235).
            let space = |bits| D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: bits };
            context.VideoProcessorSetStreamColorSpace(&processor, 0, &space(0));
            context.VideoProcessorSetOutputColorSpace(&processor, &space(1 << 2 | 1 << 4));
            Ok(Self {
                context,
                processor,
                input: input.unwrap(),
                outputs,
                next: 0,
            })
        }
    }

    fn convert(&mut self) -> Result<ID3D11Texture2D> {
        self.next = (self.next + 1) % self.outputs.len();
        let (texture, view) = &self.outputs[self.next];
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(Some(self.input.clone())),
            ..Default::default()
        };
        // SAFETY: the views are alive; the clone is released after the call.
        unsafe {
            let done = self.context.VideoProcessorBlt(
                &self.processor,
                view,
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            done?;
        }
        Ok(texture.clone())
    }
}

pub struct Screen {
    context: ID3D11DeviceContext,
    copy: IDXGIOutputDuplication,
    latest: ID3D11Texture2D,
    converter: Converter,
    pub source: (u32, u32),
    pub size: (u32, u32),
    /// There is a picture to convert.
    pub ready: bool,
}

impl Screen {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let output = gpu.output.as_ref().expect("a screen");
        // SAFETY: plain COM calls.
        let (copy, desc) = unsafe {
            let copy = output.DuplicateOutput(&gpu.device)?;
            let desc = copy.GetDesc();
            (copy, desc)
        };
        let source = (desc.ModeDesc.Width, desc.ModeDesc.Height);
        let scale = f64::min(
            1.0,
            f64::min(
                f64::from(MAX.0) / f64::from(source.0),
                f64::from(MAX.1) / f64::from(source.1),
            ),
        );
        // NV12 has a colour for every two pixels.
        let even = |length: u32| ((f64::from(length) * scale).round() as u32) & !1;
        let size = (even(source.0), even(source.1));
        let latest = gpu.texture(
            source,
            desc.ModeDesc.Format,
            D3D11_USAGE_DEFAULT,
            D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE,
            false,
        )?;
        Ok(Self {
            context: gpu.context.clone(),
            copy,
            converter: Converter::new(gpu, &latest, source, size)?,
            latest,
            source,
            size,
            ready: false,
        })
    }

    /// Whether the screen has changed within `wait`.
    pub fn next(&mut self, wait: Duration) -> Result<bool> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        // SAFETY: the pointers outlive the calls, and a frame taken is given back.
        unsafe {
            match self
                .copy
                .AcquireNextFrame(wait.as_millis() as u32, &mut info, &mut resource)
            {
                Err(error) if error.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
                other => other?,
            }
            // Zero if only the mouse has moved.
            let changed = info.LastPresentTime != 0;
            if let (true, Some(resource)) = (changed || !self.ready, resource) {
                let texture: ID3D11Texture2D = resource.cast()?;
                self.context.CopyResource(&self.latest, &texture);
                self.ready = true;
            }
            self.copy.ReleaseFrame()?;
            Ok(changed)
        }
    }

    pub fn convert(&mut self) -> Result<ID3D11Texture2D> {
        self.converter.convert()
    }
}

/// Stands in for a screen in the self test.
pub struct Pattern {
    context: ID3D11DeviceContext,
    target: ID3D11RenderTargetView,
    latest: ID3D11Texture2D,
    converter: Converter,
    size: (u32, u32),
}

impl Pattern {
    pub fn new(gpu: &Gpu, size: (u32, u32)) -> Result<Self> {
        let latest = gpu.texture(
            size,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_USAGE_DEFAULT,
            D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE,
            false,
        )?;
        let mut target = None;
        // SAFETY: the pointers outlive the call.
        unsafe {
            gpu.device
                .CreateRenderTargetView(&latest, None, Some(&mut target))?
        };
        Ok(Self {
            context: gpu.context.clone(),
            target: target.unwrap(),
            converter: Converter::new(gpu, &latest, size, size)?,
            latest,
            size,
        })
    }

    /// White, with a red box that moves right.
    pub fn draw(&mut self, step: u32) -> Result<ID3D11Texture2D> {
        let red: Vec<u8> = [0, 0, 255, 255].repeat(200 * 200);
        let left = (step * 10) % (self.size.0 - 200);
        let place = D3D11_BOX {
            left,
            top: 300,
            front: 0,
            right: left + 200,
            bottom: 500,
            back: 1,
        };
        // SAFETY: the box lies in the texture and the pixels fill it.
        unsafe {
            self.context.ClearRenderTargetView(&self.target, &[1.0; 4]);
            self.context.UpdateSubresource(
                &self.latest,
                0,
                Some(&place),
                red.as_ptr().cast(),
                800,
                0,
            );
        }
        self.converter.convert()
    }
}
