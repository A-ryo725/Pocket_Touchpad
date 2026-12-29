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
    /// The screen called `name`, or the main one, and the device it hangs on: no
    /// other can capture it.
    pub fn of_screen(name: Option<&str>) -> Result<(Self, IDXGIOutput1)> {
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
                    if is_asked_for(&output.GetDesc()?, name) {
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

/// Whether `screen` is the one `of_screen` was asked for by `name`.
fn is_asked_for(screen: &DXGI_OUTPUT_DESC, name: Option<&str>) -> bool {
    match name {
        // Its name is what GDI calls it too, ended by a zero.
        Some(name) => screen
            .DeviceName
            .iter()
            .copied()
            .take_while(|&unit| unit != 0)
            .eq(name.encode_utf16()),
        // The main screen is where the places of the desktop are counted from.
        None => {
            (
                screen.DesktopCoordinates.left,
                screen.DesktopCoordinates.top,
            ) == (0, 0)
        }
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

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::RECT;

    use super::*;

    fn screen(name: &str, left: i32, top: i32) -> DXGI_OUTPUT_DESC {
        let mut desc = DXGI_OUTPUT_DESC {
            DesktopCoordinates: RECT {
                left,
                top,
                right: left + 1440,
                bottom: top + 1080,
            },
            ..Default::default()
        };
        for (slot, unit) in desc.DeviceName.iter_mut().zip(name.encode_utf16()) {
            *slot = unit;
        }
        desc
    }

    #[test]
    fn a_screen_is_found_by_its_whole_name() {
        let third = screen(r"\\.\DISPLAY3", 1920, 0);
        assert!(is_asked_for(&third, Some(r"\\.\DISPLAY3")));
        for other in [r"\\.\DISPLAY1", r"\\.\DISPLAY", r"\\.\DISPLAY30", ""] {
            assert!(!is_asked_for(&third, Some(other)), "{other}");
        }
    }

    #[test]
    fn without_a_name_it_is_the_screen_the_desktop_is_counted_from() {
        assert!(is_asked_for(&screen(r"\\.\DISPLAY2", 0, 0), None));
        assert!(!is_asked_for(&screen(r"\\.\DISPLAY1", -1440, 0), None));
        assert!(!is_asked_for(&screen(r"\\.\DISPLAY1", 0, 100), None));
    }

    #[test]
    fn a_screen_that_is_not_there_is_not_taken_for_the_main_one() {
        assert!(Gpu::of_screen(Some(r"\\.\DISPLAY99")).is_err());
    }
}
