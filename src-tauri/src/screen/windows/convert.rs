//! From what is captured to what the encoder takes.

use windows::core::{s, Result, PCSTR};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::geometry::{fit, surface_at, upright, Cursor, Turn};
use super::gpu::Gpu;

const SHADERS: &str = r"
Texture2D<float4> image : register(t0);
Texture2D<float4> cursor : register(t1);
Texture2D<float> invert : register(t2);
SamplerState smooth : register(s0);
cbuffer Place : register(b0) {
    // Where the picture's top left is on the surface, then its two directions.
    float4 origin;
    float4 across;
    float4 down;
    // Left, top, width and height of the cursor on the picture.
    float4 pointer;
};
struct Point { float4 at : SV_Position; float2 uv : TEXCOORD; };
Point whole(uint id : SV_VertexID) {
    Point p;
    p.uv = float2((id << 1) & 2, id & 2);
    p.at = float4(p.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return p;
}
float3 color(float2 uv) {
    float2 from = origin.xy + uv.x * across.xy + uv.y * down.xy;
    float3 c = image.SampleLevel(smooth, from, 0).rgb;
    float2 on = (uv - pointer.xy) / max(pointer.zw, 1e-6);
    if (pointer.z > 0 && all(on >= 0) && all(on < 1)) {
        float4 over = cursor.SampleLevel(smooth, on, 0);
        c = lerp(c, over.rgb, over.a);
        c = abs(c - invert.SampleLevel(smooth, on, 0));
    }
    return c;
}
// BT.709, 16 to 235.
float luma(Point p) : SV_Target {
    return (16 + 219 * dot(color(p.uv), float3(0.2126, 0.7152, 0.0722))) / 255;
}
float2 chroma(Point p) : SV_Target {
    float3 c = color(p.uv);
    float y = dot(c, float3(0.2126, 0.7152, 0.0722));
    return (128 + 224 * float2((c.b - y) / 1.8556, (c.r - y) / 1.5748)) / 255;
}";

struct Output {
    texture: ID3D11Texture2D,
    luma: ID3D11RenderTargetView,
    chroma: ID3D11RenderTargetView,
}

/// As the shaders have it.
#[repr(C)]
#[derive(Default)]
struct Place {
    origin: [f32; 4],
    across: [f32; 4],
    down: [f32; 4],
    pointer: [f32; 4],
}

struct Pointer {
    color: ID3D11ShaderResourceView,
    invert: ID3D11ShaderResourceView,
    size: (u32, u32),
}

/// Draws the captured surface and the cursor the right way up into NV12 of the
/// size to send, by shaders: unlike the video processor these need no video
/// hardware, so they can be tested anywhere.
pub struct Converter {
    gpu: Gpu,
    input: ID3D11ShaderResourceView,
    turn: Turn,
    /// Of the screen as the user sees it.
    screen: (u32, u32),
    place: ID3D11Buffer,
    pointer: Option<Pointer>,
    vertex: ID3D11VertexShader,
    luma: ID3D11PixelShader,
    chroma: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    /// Several, as an encoder may hold on to the last.
    outputs: Vec<Output>,
    next: usize,
    /// Of the pictures.
    pub size: (u32, u32),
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
    pub fn new(gpu: &Gpu, surface: &ID3D11Texture2D, turn: Turn) -> Result<Self> {
        let device = &gpu.device;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: the pointer outlives the call.
        unsafe { surface.GetDesc(&mut desc) };
        let size = fit((desc.Width, desc.Height), turn);
        let screen = upright((desc.Width, desc.Height), turn);
        let mut place = None;
        let (mut input, mut vertex, mut luma, mut chroma, mut sampler) =
            (None, None, None, None, None);
        // SAFETY: the pointers outlive the calls, and the views match their textures.
        unsafe {
            device.CreateShaderResourceView(surface, None, Some(&mut input))?;
            let buffer = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<Place>() as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            device.CreateBuffer(&buffer, None, Some(&mut place))?;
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
                gpu: gpu.clone(),
                input: input.unwrap(),
                turn,
                screen,
                place: place.unwrap(),
                pointer: None,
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

    pub fn set_cursor(&mut self, cursor: &Cursor) -> Result<()> {
        let size = (cursor.width, cursor.height);
        let view = |format, bytes: &[u8], width: u32| -> Result<ID3D11ShaderResourceView> {
            let bind = D3D11_BIND_SHADER_RESOURCE;
            let texture = self
                .gpu
                .texture(size, format, D3D11_USAGE_DEFAULT, bind, false)?;
            assert_eq!(bytes.len(), (width * size.1) as usize);
            let mut view = None;
            // SAFETY: the bytes fill the texture.
            unsafe {
                let from = bytes.as_ptr().cast();
                self.gpu
                    .context
                    .UpdateSubresource(&texture, 0, None, from, width, 0);
                self.gpu
                    .device
                    .CreateShaderResourceView(&texture, None, Some(&mut view))?;
            }
            Ok(view.unwrap())
        };
        self.pointer = Some(Pointer {
            color: view(DXGI_FORMAT_B8G8R8A8_UNORM, &cursor.bgra, size.0 * 4)?,
            invert: view(DXGI_FORMAT_R8_UNORM, &cursor.invert, size.0)?,
            size,
        });
        Ok(())
    }

    fn placed(&self, cursor_at: Option<(i32, i32)>) -> Place {
        let origin = surface_at(self.turn, 0.0, 0.0);
        let towards = |x, y| {
            let to = surface_at(self.turn, x, y);
            [to.0 - origin.0, to.1 - origin.1, 0.0, 0.0]
        };
        let mut pointer = [0.0; 4];
        if let (Some((x, y)), Some(shape)) = (cursor_at, &self.pointer) {
            let (width, height) = (self.screen.0 as f32, self.screen.1 as f32);
            pointer = [
                x as f32 / width,
                y as f32 / height,
                shape.size.0 as f32 / width,
                shape.size.1 as f32 / height,
            ];
        }
        Place {
            origin: [origin.0, origin.1, 0.0, 0.0],
            across: towards(1.0, 0.0),
            down: towards(0.0, 1.0),
            pointer,
        }
    }

    /// The surface as it is now, with the cursor's top left there.
    pub fn convert(&mut self, cursor_at: Option<(i32, i32)>) -> ID3D11Texture2D {
        let place = self.placed(cursor_at);
        self.next = (self.next + 1) % self.outputs.len();
        let output = &self.outputs[self.next];
        let context = &self.gpu.context;
        let pointer = self.pointer.as_ref();
        let views = [
            Some(self.input.clone()),
            pointer.map(|p| p.color.clone()),
            pointer.map(|p| p.invert.clone()),
        ];
        // SAFETY: everything set is alive, and taken off again.
        unsafe {
            context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.vertex, None);
            let from = std::ptr::from_ref(&place).cast();
            context.UpdateSubresource(&self.place, 0, None, from, 0, 0);
            context.PSSetConstantBuffers(0, Some(&[Some(self.place.clone())]));
            context.PSSetShaderResources(0, Some(&views));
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
            context.PSSetShaderResources(0, Some(&[None, None, None]));
            context.Flush();
        }
        output.texture.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::super::gpu::Reader;
    use super::*;

    const RED: [u8; 4] = [0, 0, 255, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [255, 0, 0, 255];
    const WHITE: [u8; 4] = [255; 4];
    /// The same in BT.709, 16 to 235.
    const RED_YUV: [u8; 3] = [63, 102, 240];
    const GREEN_YUV: [u8; 3] = [173, 42, 26];
    const BLUE_YUV: [u8; 3] = [32, 240, 118];
    const WHITE_YUV: [u8; 3] = [235, 128, 128];
    const BLACK_YUV: [u8; 3] = [16, 128, 128];

    /// 64 by 32: red and green over blue and white.
    fn surface(gpu: &Gpu) -> ID3D11Texture2D {
        let mut pixels = vec![];
        for y in 0..32 {
            for x in 0..64 {
                pixels.extend(match (x < 32, y < 16) {
                    (true, true) => RED,
                    (false, true) => GREEN,
                    (true, false) => BLUE,
                    (false, false) => WHITE,
                });
            }
        }
        let bind = D3D11_BIND_SHADER_RESOURCE;
        let format = DXGI_FORMAT_B8G8R8A8_UNORM;
        let texture = gpu
            .texture((64, 32), format, D3D11_USAGE_DEFAULT, bind, false)
            .unwrap();
        // SAFETY: the pixels fill the texture.
        unsafe {
            let from = pixels.as_ptr().cast();
            gpu.context
                .UpdateSubresource(&texture, 0, None, from, 64 * 4, 0);
        }
        texture
    }

    /// The colour at each of these places.
    fn colours<const N: usize>(
        gpu: &Gpu,
        converter: &mut Converter,
        cursor_at: Option<(i32, i32)>,
        places: [(usize, usize); N],
    ) -> [[u8; 3]; N] {
        let picture = converter.convert(cursor_at);
        let (width, height) = (converter.size.0 as usize, converter.size.1 as usize);
        let reader = Reader::new(gpu, converter.size).unwrap();
        let mut bytes = vec![0; reader.length()];
        reader.read(&picture, &mut bytes).unwrap();
        places.map(|(x, y)| {
            let chroma = width * height + y / 2 * width + x / 2 * 2;
            [bytes[y * width + x], bytes[chroma], bytes[chroma + 1]]
        })
    }

    #[track_caller]
    fn assert_close<const N: usize>(found: [[u8; 3]; N], expected: [[u8; 3]; N]) {
        for (found, expected) in found.iter().zip(&expected) {
            let close = found.iter().zip(expected).all(|(a, b)| a.abs_diff(*b) <= 2);
            assert!(close, "{found:?} is not {expected:?}");
        }
    }

    #[test]
    fn colours_and_corners_are_kept_however_the_screen_is_turned() {
        let gpu = Gpu::for_tests();
        let surface = surface(&gpu);
        for (turn, size, expected) in [
            (
                Turn::None,
                (64, 32),
                [RED_YUV, GREEN_YUV, BLUE_YUV, WHITE_YUV],
            ),
            (
                Turn::Quarter,
                (32, 64),
                [BLUE_YUV, RED_YUV, WHITE_YUV, GREEN_YUV],
            ),
            (
                Turn::Half,
                (64, 32),
                [WHITE_YUV, BLUE_YUV, GREEN_YUV, RED_YUV],
            ),
            (
                Turn::ThreeQuarters,
                (32, 64),
                [GREEN_YUV, WHITE_YUV, RED_YUV, BLUE_YUV],
            ),
        ] {
            let mut converter = Converter::new(&gpu, &surface, turn).unwrap();
            assert_eq!(converter.size, size);
            let (right, bottom) = (size.0 as usize - 3, size.1 as usize - 3);
            let corners = [(2, 2), (right, 2), (2, bottom), (right, bottom)];
            assert_close(colours(&gpu, &mut converter, None, corners), expected);
        }
    }

    #[test]
    fn the_cursor_is_drawn_where_it_is_and_nowhere_else() {
        let gpu = Gpu::for_tests();
        let mut converter = Converter::new(&gpu, &surface(&gpu), Turn::None).unwrap();
        let shown = Some((40, 20));
        let places = [(42, 26), (50, 26), (38, 26), (60, 26)];
        // Nothing is known of its shape yet.
        assert_close(colours(&gpu, &mut converter, shown, places), [WHITE_YUV; 4]);

        // The left half is red, the right one inverts, and all of it is 16 by 12.
        let row = |left: &[u8], right: &[u8]| [left.repeat(8), right.repeat(8)].concat();
        let cursor = Cursor {
            width: 16,
            height: 12,
            bgra: row(&RED, &[0; 4]).repeat(12),
            invert: row(&[0], &[255]).repeat(12),
        };
        converter.set_cursor(&cursor).unwrap();
        let expected = [RED_YUV, BLACK_YUV, WHITE_YUV, WHITE_YUV];
        assert_close(colours(&gpu, &mut converter, shown, places), expected);
        assert_close(colours(&gpu, &mut converter, None, places), [WHITE_YUV; 4]);
    }
}
