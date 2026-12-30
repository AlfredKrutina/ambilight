//! Windows Graphics Capture fallback used when DXGI duplication fails or returns black frames.

#![cfg(windows)]

use std::sync::Arc;

use ambilight_core::mapping::MonitorInfo;
use windows::core::Interface;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureAccess, GraphicsCaptureAccessKind, GraphicsCaptureItem,
    GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::Security::Authorization::AppCapabilityAccess::AppCapabilityAccessStatus;

use super::FrameRgb;

pub struct WgcCap {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    staging: Option<ID3D11Texture2D>,
    staging_w: u32,
    staging_h: u32,
}

impl WgcCap {
    pub fn open(mon: &MonitorInfo) -> Option<Self> {
        match unsafe { open_inner(mon) } {
            Ok(cap) => Some(cap),
            Err(e) => {
                tracing::warn!(
                    monitor = %mon.monitor_stable_id,
                    error = %e,
                    "WGC open failed"
                );
                None
            }
        }
    }

    pub fn grab(&mut self) -> Option<FrameRgb> {
        unsafe { self.grab_inner().ok().flatten() }
    }

    unsafe fn grab_inner(&mut self) -> windows::core::Result<Option<FrameRgb>> {
        let frame = match self.pool.TryGetNextFrame() {
            Ok(f) => f,
            Err(_) => return Ok(None),
        };
        let surface = frame.Surface()?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast()?;
        let tex: ID3D11Texture2D = access.GetInterface()?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        tex.GetDesc(&mut desc);
        if self.staging.is_none() || self.staging_w != desc.Width || self.staging_h != desc.Height {
            let staging_desc = D3D11_TEXTURE2D_DESC {
                Width: desc.Width,
                Height: desc.Height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging = None;
            self.device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))?;
            self.staging = staging;
            self.staging_w = desc.Width;
            self.staging_h = desc.Height;
        }
        let staging = self.staging.as_ref().unwrap();
        self.context.CopyResource(staging, &tex);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        self.context
            .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let w = desc.Width.max(1);
        let h = desc.Height.max(1);
        let pitch = mapped.RowPitch as usize;
        let src = mapped.pData as *const u8;
        let need = pitch.saturating_mul(h as usize);
        let mut bgra = vec![0u8; need];
        std::ptr::copy_nonoverlapping(src, bgra.as_mut_ptr(), need);
        let dw = 480u32.min(w).max(1);
        let dh = ((dw as u64 * h as u64) / w.max(1) as u64).max(1) as u32;
        let mut rgb = vec![0u8; (dw * dh * 3) as usize];
        for y in 0..dh as usize {
            let sy = y * h as usize / dh as usize;
            let row = src.add(sy * pitch);
            for x in 0..dw as usize {
                let sx = x * w as usize / dw as usize;
                let p = row.add(sx * 4);
                let i = (y * dw as usize + x) * 3;
                rgb[i] = *p.add(2);
                rgb[i + 1] = *p.add(1);
                rgb[i + 2] = *p;
            }
        }
        self.context.Unmap(staging, 0);
        Ok(Some(FrameRgb {
            w: dw,
            h: dh,
            full_w: w,
            full_h: h,
            rgb,
            bgra: Arc::new(bgra),
            pitch: pitch as u32,
        }))
    }
}

impl Drop for WgcCap {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn request_borderless_access() {
    match GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless) {
        Ok(op) => match op.get() {
            Ok(status) if status == AppCapabilityAccessStatus::Allowed => {}
            Ok(status) => {
                tracing::warn!(
                    status = status.0,
                    "WGC borderless access was not granted"
                );
            }
            Err(e) => {
                tracing::warn!(error = %e, "WGC borderless access request failed");
            }
        },
        Err(e) => {
            tracing::warn!(error = %e, "WGC borderless access is unavailable");
        }
    }
}

fn hide_capture_border(session: &GraphicsCaptureSession) -> windows::core::Result<()> {
    session.SetIsBorderRequired(false)?;
    if session.IsBorderRequired()? {
        return Err(windows::core::Error::new(
            windows::core::HRESULT(0x80070005u32 as i32),
            "WGC capture border is still required",
        ));
    }
    Ok(())
}

unsafe fn open_inner(mon: &MonitorInfo) -> windows::core::Result<WgcCap> {
    let _ = RoInitialize(RO_INIT_MULTITHREADED);
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    D3D11CreateDevice(
        None,
        D3D_DRIVER_TYPE_HARDWARE,
        None,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        None,
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        Some(&mut context),
    )?;
    let device = device.unwrap();
    let context = context.unwrap();
    let dxgi: IDXGIDevice = device.cast()?;
    let inspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?;
    let d3d: IDirect3DDevice = inspectable.cast()?;
    let pt = POINT {
        x: mon.logical_x + mon.logical_w / 2,
        y: mon.logical_y + mon.logical_h / 2,
    };
    let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let interop: IGraphicsCaptureItemInterop =
        windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    let item: GraphicsCaptureItem = interop.CreateForMonitor(hmon)?;
    let size = item.Size()?;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &d3d,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        2,
        size,
    )?;
    let session = pool.CreateCaptureSession(&item)?;
    if hide_capture_border(&session).is_err() {
        request_borderless_access();
    }
    if let Err(e) = hide_capture_border(&session) {
        tracing::warn!(
            monitor = %mon.monitor_stable_id,
            error = %e,
            "WGC border could not be disabled; refusing capture"
        );
        let _ = session.Close();
        let _ = pool.Close();
        return Err(e);
    }
    session.StartCapture()?;
    Ok(WgcCap {
        device,
        context,
        pool,
        session,
        staging: None,
        staging_w: 0,
        staging_h: 0,
    })
}
