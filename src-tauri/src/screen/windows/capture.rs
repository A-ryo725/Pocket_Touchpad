//! What the main screen shows, and its cursor.

use std::time::Duration;

use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

use super::super::geometry::{cursor, Cursor, CursorKind, Turn};
use super::gpu::Gpu;

pub struct Capture {
    gpu: Gpu,
    output: IDXGIOutputDuplication,
    pub turn: Turn,
    /// The screen as last captured, once there is one.
    pub surface: Option<ID3D11Texture2D>,
    /// Its top left on the screen as the user sees it, while it is shown.
    pub cursor_at: Option<(i32, i32)>,
    /// Another shape than before, until taken.
    pub cursor: Option<Cursor>,
}

impl Capture {
    pub fn new(gpu: &Gpu, screen: &IDXGIOutput1) -> Result<Self> {
        // SAFETY: plain COM calls.
        let (output, desc) = unsafe {
            let output = screen.DuplicateOutput(&gpu.device)?;
            let desc = output.GetDesc();
            (output, desc)
        };
        let turn = match desc.Rotation {
            DXGI_MODE_ROTATION_ROTATE90 => Turn::Quarter,
            DXGI_MODE_ROTATION_ROTATE180 => Turn::Half,
            DXGI_MODE_ROTATION_ROTATE270 => Turn::ThreeQuarters,
            _ => Turn::None,
        };
        Ok(Self {
            gpu: gpu.clone(),
            output,
            turn,
            surface: None,
            cursor_at: None,
            cursor: None,
        })
    }

    /// Whether anything has changed within `wait`.
    pub fn next(&mut self, wait: Duration) -> Result<bool> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut frame = None;
        // SAFETY: the pointers outlive the call.
        let acquired = unsafe {
            self.output
                .AcquireNextFrame(wait.as_millis() as u32, &mut info, &mut frame)
        };
        match acquired {
            Err(error) if error.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
            other => other?,
        }
        let changed = self.take(&info, frame);
        // SAFETY: a frame has been acquired.
        unsafe { self.output.ReleaseFrame()? };
        changed
    }

    fn take(
        &mut self,
        info: &DXGI_OUTDUPL_FRAME_INFO,
        frame: Option<IDXGIResource>,
    ) -> Result<bool> {
        let mut changed = false;
        // The time is zero when only the cursor has moved.
        if let (true, Some(frame)) = (info.LastPresentTime != 0 || self.surface.is_none(), frame) {
            self.copy(&frame.cast()?)?;
            changed = true;
        }
        if info.PointerShapeBufferSize > 0 {
            self.cursor = self.shape(info.PointerShapeBufferSize)?;
            changed = true;
        }
        if info.LastMouseUpdateTime != 0 {
            let at = info.PointerPosition.Position;
            let now = info.PointerPosition.Visible.as_bool();
            let at = now.then_some((at.x, at.y));
            changed |= at != self.cursor_at;
            self.cursor_at = at;
        }
        Ok(changed)
    }

    fn copy(&mut self, frame: &ID3D11Texture2D) -> Result<()> {
        if self.surface.is_none() {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            // SAFETY: the pointer outlives the call.
            unsafe { frame.GetDesc(&mut desc) };
            self.surface = Some(self.gpu.texture(
                (desc.Width, desc.Height),
                desc.Format,
                D3D11_USAGE_DEFAULT,
                D3D11_BIND_SHADER_RESOURCE,
                false,
            )?);
        }
        if let Some(surface) = &self.surface {
            // SAFETY: both have the same size and format.
            unsafe { self.gpu.context.CopyResource(surface, frame) };
        }
        Ok(())
    }

    fn shape(&self, size: u32) -> Result<Option<Cursor>> {
        let mut bytes = vec![0; size as usize];
        let mut info = DXGI_OUTDUPL_POINTER_SHAPE_INFO::default();
        let mut needed = 0;
        // SAFETY: the buffer is as long as is said.
        unsafe {
            self.output.GetFramePointerShape(
                size,
                bytes.as_mut_ptr().cast(),
                &mut needed,
                &mut info,
            )?;
        }
        let kind = match DXGI_OUTDUPL_POINTER_SHAPE_TYPE(info.Type as i32) {
            DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME => CursorKind::Monochrome,
            DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR => CursorKind::MaskedColor,
            _ => CursorKind::Color,
        };
        Ok(cursor(kind, info.Width, info.Height, info.Pitch, &bytes))
    }
}
