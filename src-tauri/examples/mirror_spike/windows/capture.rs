//! The main screen, from the GPU it hangs on, as NV12 textures.

use std::time::Duration;

use windows::core::{s, Interface, Result, PCSTR};
use windows::Win32::Foundation::{E_FAIL, HMODULE};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN,
    D3D_DRIVER_TYPE_WARP,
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

const SHADERS: &str = r"
Texture2D<float4> image : register(t0);
SamplerState smooth : register(s0);
struct Point { float4 at : SV_Position; float2 uv : TEXCOORD; };
Point whole(uint id : SV_VertexID) {
    Point p;
    p.uv = float2((id << 1) & 2, id & 2);
    p.at = float4(p.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return p;
}
// BT.709, 16 to 235.
float luma(Point p) : SV_Target {
    float3 c = image.Sample(smooth, p.uv).rgb;
    return (16 + 219 * dot(c, float3(0.2126, 0.7152, 0.0722))) / 255;
}
float2 chroma(Point p) : SV_Target {
    float3 c = image.Sample(smooth, p.uv).rgb;
    float y = dot(c, float3(0.2126, 0.7152, 0.0722));
    return (128 + 224 * float2((c.b - y) / 1.8556, (c.r - y) / 1.5748)) / 255;
}";

struct Output {
    texture: ID3D11Texture2D,
    luma: ID3D11RenderTargetView,
    chroma: ID3D11RenderTargetView,
}

/// Turns BGRA of one size into NV12 of another, by shaders: unlike the video
/// processor these need no video hardware, so they can be tested anywhere.
struct Converter {
    context: ID3D11DeviceContext,
    input: ID3D11ShaderResourceView,
    vertex: ID3D11VertexShader,
    luma: ID3D11PixelShader,
    chroma: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    /// Several, as an encoder may hold on to the last.
    outputs: Vec<Output>,
    next: usize,
    size: (u32, u32),
}

fn compile(entry: PCSTR, target: PCSTR) -> Result<Vec<u8>> {
    let mut code = None;
    // SAFETY: the text outlives the call, and the blob is read while alive.
    unsafe {
        D3DCompile(
            SHADERS.as_ptr().cast(),
            SHADERS.len(),
            None,
            None,
            None,
            entry,
            target,
            0,
            0,
            &mut code,
            None,
        )?;
        let code = code.unwrap();
        let bytes =
            std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize());
        Ok(bytes.to_vec())
    }
}

impl Converter {
    fn new(gpu: &Gpu, source: &ID3D11Texture2D, size: (u32, u32)) -> Result<Self> {
        let device = &gpu.device;
        let (mut input, mut vertex, mut luma, mut chroma, mut sampler) =
            (None, None, None, None, None);
        // SAFETY: the pointers outlive the calls, and the views match their textures.
        unsafe {
            device.CreateShaderResourceView(source, None, Some(&mut input))?;
            let code = compile(s!("whole"), s!("vs_4_0"))?;
            device.CreateVertexShader(&code, None, Some(&mut vertex))?;
            let code = compile(s!("luma"), s!("ps_4_0"))?;
            device.CreatePixelShader(&code, None, Some(&mut luma))?;
            let code = compile(s!("chroma"), s!("ps_4_0"))?;
            device.CreatePixelShader(&code, None, Some(&mut chroma))?;
            let desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            device.CreateSamplerState(&desc, Some(&mut sampler))?;
            let mut outputs = Vec::new();
            for _ in 0..4 {
                let texture = gpu.texture(
                    size,
                    DXGI_FORMAT_NV12,
                    D3D11_USAGE_DEFAULT,
                    D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE,
                    false,
                )?;
                // The format picks the plane.
                let plane = |format| -> Result<ID3D11RenderTargetView> {
                    let desc = D3D11_RENDER_TARGET_VIEW_DESC {
                        Format: format,
                        ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
                        ..Default::default()
                    };
                    let mut view = None;
                    device.CreateRenderTargetView(&texture, Some(&desc), Some(&mut view))?;
                    Ok(view.unwrap())
                };
                outputs.push(Output {
                    luma: plane(DXGI_FORMAT_R8_UNORM)?,
                    chroma: plane(DXGI_FORMAT_R8G8_UNORM)?,
                    texture,
                });
            }
            Ok(Self {
                context: gpu.context.clone(),
                input: input.unwrap(),
                vertex: vertex.unwrap(),
                luma: luma.unwrap(),
                chroma: chroma.unwrap(),
                sampler: sampler.unwrap(),
                outputs,
                next: 0,
                size,
            })
        }
    }

    fn convert(&mut self) -> ID3D11Texture2D {
        self.next = (self.next + 1) % self.outputs.len();
        let output = &self.outputs[self.next];
        let context = &self.context;
        // SAFETY: everything set is alive, and taken off again.
        unsafe {
            context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.vertex, None);
            context.PSSetShaderResources(0, Some(&[Some(self.input.clone())]));
            context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            for (shader, view, part) in [
                (&self.luma, &output.luma, 1),
                (&self.chroma, &output.chroma, 2),
            ] {
                let area = D3D11_VIEWPORT {
                    Width: (self.size.0 / part) as f32,
                    Height: (self.size.1 / part) as f32,
                    MaxDepth: 1.0,
                    ..Default::default()
                };
                context.RSSetViewports(Some(&[area]));
                context.OMSetRenderTargets(Some(&[Some(view.clone())]), None);
                context.PSSetShader(shader, None);
                context.Draw(3, 0);
            }
            context.OMSetRenderTargets(Some(&[None]), None);
            context.PSSetShaderResources(0, Some(&[None]));
            context.Flush();
        }
        output.texture.clone()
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
            converter: Converter::new(gpu, &latest, size)?,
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

    pub fn convert(&mut self) -> ID3D11Texture2D {
        self.converter.convert()
    }
}

/// Stands in for a screen in the self test: larger than what is sent, white,
/// with a red box that moves right.
pub struct Pattern {
    context: ID3D11DeviceContext,
    target: ID3D11RenderTargetView,
    latest: ID3D11Texture2D,
    converter: Converter,
}

impl Pattern {
    pub fn new(gpu: &Gpu, size: (u32, u32)) -> Result<Self> {
        let latest = gpu.texture(
            (2560, 1440),
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_USAGE_DEFAULT,
            D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE,
            false,
        )?;
        let mut target = None;
        // SAFETY: the pointers outlive the call.
        unsafe {
            gpu.device
                .CreateRenderTargetView(&latest, None, Some(&mut target))?;
        }
        Ok(Self {
            context: gpu.context.clone(),
            target: target.unwrap(),
            converter: Converter::new(gpu, &latest, size)?,
            latest,
        })
    }

    pub fn draw(&mut self, step: u32) -> ID3D11Texture2D {
        let red: Vec<u8> = [0, 0, 255, 255].repeat(200 * 200);
        let left = (step * 10) % 2360;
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
            let pixels = red.as_ptr().cast();
            self.context
                .UpdateSubresource(&self.latest, 0, Some(&place), pixels, 800, 0);
        }
        self.converter.convert()
    }
}
