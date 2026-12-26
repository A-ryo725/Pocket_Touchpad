//! The graphics device, and moving pictures in and out of it.

use windows::core::{Interface, Result};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_UNKNOWN};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

#[derive(Clone)]
pub struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
}

impl Gpu {
    /// The one the main screen hangs on: no other can capture it.
    pub fn of_main_screen() -> Result<(Self, IDXGIOutput1)> {
        // Temporary: the monitor trial films the screen named here instead,
        // such as `\\.\DISPLAY3`.
        let named = std::env::var("POCKETPAD_SPIKE_DISPLAY").ok();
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
                    let desc = output.GetDesc()?;
                    let at = desc.DesktopCoordinates;
                    let wanted = match &named {
                        Some(named) => {
                            String::from_utf16_lossy(&desc.DeviceName).trim_end_matches('\0')
                                == named
                        }
                        None => (at.left, at.top) == (0, 0),
                    };
                    if wanted {
                        let adapter: IDXGIAdapter = adapter.cast()?;
                        let gpu = Self::on(Some(&adapter), D3D_DRIVER_TYPE_UNKNOWN)?;
                        return Ok((gpu, output.cast()?));
                    }
                }
            }
        }
        Err(DXGI_ERROR_NOT_FOUND.into())
    }

    /// Drawn by the processor, so that there is one anywhere.
    #[cfg(test)]
    pub fn for_tests() -> Self {
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
        Self::on(None, D3D_DRIVER_TYPE_WARP).unwrap()
    }

    fn on(adapter: Option<&IDXGIAdapter>, kind: D3D_DRIVER_TYPE) -> Result<Self> {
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
        Ok(Self { device, context })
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

/// Reads NV12 pictures of one size into memory.
pub struct Reader {
    context: ID3D11DeviceContext,
    staging: ID3D11Texture2D,
    size: (u32, u32),
}

impl Reader {
    pub fn new(gpu: &Gpu, size: (u32, u32)) -> Result<Self> {
        let staging = gpu.texture(
            size,
            DXGI_FORMAT_NV12,
            D3D11_USAGE_STAGING,
            D3D11_BIND_FLAG(0),
            true,
        )?;
        Ok(Self {
            context: gpu.context.clone(),
            staging,
            size,
        })
    }

    /// The length of a picture: a byte of luma for each pixel, and two of
    /// chroma for each four.
    pub fn length(&self) -> usize {
        self.size.0 as usize * self.size.1 as usize * 3 / 2
    }

    /// `to` is `length` long.
    pub fn read(&self, texture: &ID3D11Texture2D, to: &mut [u8]) -> Result<()> {
        assert_eq!(to.len(), self.length());
        let width = self.size.0 as usize;
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: the mapping has a pitch for each row of both planes, and is
        // read only until it is taken back.
        unsafe {
            self.context.CopyResource(&self.staging, texture);
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            for (y, row) in to.chunks_exact_mut(width).enumerate() {
                let from = map.pData.cast::<u8>().add(y * map.RowPitch as usize);
                row.copy_from_slice(std::slice::from_raw_parts(from, width));
            }
            self.context.Unmap(&self.staging, 0);
        }
        Ok(())
    }
}
