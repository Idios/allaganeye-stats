use crate::{CaptureError, CaptureMode, CapturedFrame, DisplayModeState, ScreenCaptureProvider};
use allaganeye_core::{OcrWord, TextOcrProvider};
use chrono::Utc;
use image::{GrayImage, RgbImage};
use windows::core::{factory, Interface, HSTRING};
use windows::Globalization::Language;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Graphics::SizeInt32;
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIDevice, IDXGIOutput1, IDXGIOutput5, IDXGIOutputDuplication,
    DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetClientRect, GetForegroundWindow, IsWindow,
};

/// Non-intrusive FF14 display mode probe using Shell notification state + foreground HWND only.
/// Never opens FF14's process or reads memory.
pub fn probe_ff14_display_mode() -> DisplayModeState {
    let Some(ff14_hwnd) = find_ff14_hwnd() else {
        return DisplayModeState::NotForeground;
    };
    unsafe {
        let fg = GetForegroundWindow();
        if fg != ff14_hwnd {
            return DisplayModeState::NotForeground;
        }
        match SHQueryUserNotificationState() {
            Ok(state) if state == QUNS_RUNNING_D3D_FULL_SCREEN => {
                DisplayModeState::ExclusiveFullscreen
            }
            _ => DisplayModeState::WindowedOrBorderless,
        }
    }
}

/// Non-intrusive FF14 window handle lookup (`FindWindowW` only; never opens process handle).
pub fn find_ff14_hwnd() -> Option<HWND> {
    unsafe {
        let class_name = HSTRING::from("FFXIVGAME");
        let hwnd: HWND = FindWindowW(&class_name, None).ok()?;
        if hwnd.0.is_null() {
            None
        } else {
            Some(hwnd)
        }
    }
}

/// Non-intrusive FF14 client rectangle lookup (window geometry only; never opens process handle).
pub fn find_ff14_client_rect() -> Option<(i32, i32, u32, u32)> {
    unsafe {
        let hwnd = find_ff14_hwnd()?;
        let mut rect = RECT::default();
        GetClientRect(hwnd, &mut rect).ok()?;
        let mut pt = POINT { x: 0, y: 0 };
        if !ClientToScreen(hwnd, &mut pt).as_bool() {
            return None;
        }
        let w = (rect.right - rect.left).max(0) as u32;
        let h = (rect.bottom - rect.top).max(0) as u32;
        if w < 640 || h < 360 {
            return None;
        }
        Some((pt.x, pt.y, w, h))
    }
}

/// Query the Windows HDR SDR content white-level multiplier for a monitor GDI device name
/// (e.g. `\\.\DISPLAY1`). Returns `sdrWhiteLevel / 1000.0` (1.0 = 80 nits, 3.0 = 240 nits).
fn query_monitor_sdr_white_scale(gdi_device_name: &[u16]) -> Option<f32> {
    unsafe {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count).0
            != 0
        {
            return None;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
        .0 != 0
        {
            return None;
        }
        let target_name = gdi_device_name
            .iter()
            .take_while(|&&c| c != 0)
            .copied()
            .collect::<Vec<u16>>();
        for path in paths.iter().take(path_count as usize) {
            let mut src_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut src_name.header) != 0 {
                continue;
            }
            let cur_name = src_name
                .viewGdiDeviceName
                .iter()
                .take_while(|&&c| c != 0)
                .copied()
                .collect::<Vec<u16>>();
            if cur_name != target_name {
                continue;
            }
            let mut sdr = DISPLAYCONFIG_SDR_WHITE_LEVEL {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                    size: std::mem::size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32,
                    adapterId: path.targetInfo.adapterId,
                    id: path.targetInfo.id,
                },
                SDRWhiteLevel: 0,
            };
            if DisplayConfigGetDeviceInfo(&mut sdr.header) == 0 && sdr.SDRWhiteLevel > 0 {
                return Some((sdr.SDRWhiteLevel as f32 / 1000.0).clamp(1.0, 12.0));
            }
        }
        None
    }
}

/// Convert IEEE-754 binary16 (half-float) to f32 for DXGI_FORMAT_R16G16B16A16_FLOAT HDR frames.
#[inline]
fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits >> 15) & 1) as u32;
    let exp = ((bits >> 10) & 0x1F) as u32;
    let frac = (bits & 0x03FF) as u32;
    let f32_bits = if exp == 0 {
        if frac == 0 {
            sign << 31
        } else {
            let mut e = 127u32 - 14;
            let mut f = frac;
            while (f & 0x0400) == 0 {
                f <<= 1;
                e -= 1;
            }
            f &= 0x03FF;
            (sign << 31) | (e << 23) | (f << 13)
        }
    } else if exp == 0x1F {
        (sign << 31) | (0xFF << 23) | (frac << 13)
    } else {
        (sign << 31) | ((exp + 112) << 23) | (frac << 13)
    };
    f32::from_bits(f32_bits)
}

/// Precomputed 4096-entry linear-to-sRGB LUT for fast 4K HDR capture (< 25ms/frame vs ~600ms powf).
fn srgb_lut() -> &'static [u8; 4096] {
    static LUT: std::sync::OnceLock<[u8; 4096]> = std::sync::OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = [0u8; 4096];
        for (i, slot) in table.iter_mut().enumerate() {
            let c = i as f32 / 4095.0;
            let srgb = if c <= 0.003_130_8 {
                12.92 * c
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            };
            *slot = (srgb * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        table
    })
}

/// Convert linear scRGB component (already divided by SDR white scale) to 8-bit sRGB via LUT.
#[cfg(test)]
#[inline]
fn linear_to_srgb_u8(linear: f32) -> u8 {
    let idx = (linear.clamp(0.0, 1.0) * 4095.0).round() as usize;
    srgb_lut()[idx.min(4095)]
}

/// Classify transient Windows desktop/display HRESULTs that resolve automatically
/// once screen lock, UAC, sleep, HDR/mode switch, or GPU reset finishes.
pub fn is_transient_capture_hresult(code: i32) -> bool {
    matches!(
        code as u32,
        0x8007_0005 // E_ACCESSDENIED (Lock screen / UAC / Ctrl+Alt+Del secure desktop)
            | 0x887A_0026 // DXGI_ERROR_ACCESS_LOST
            | 0x887A_0028 // DXGI_ERROR_SESSION_DISCONNECTED
            | 0x887A_0022 // DXGI_ERROR_NOT_CURRENTLY_AVAILABLE
            | 0x887A_0025 // DXGI_ERROR_MODE_CHANGE_IN_PROGRESS
            | 0x887A_0005 // DXGI_ERROR_DEVICE_REMOVED
            | 0x887A_0007 // DXGI_ERROR_DEVICE_RESET
    )
}

fn map_win_capture_err(err: &windows::core::Error, context: &str) -> CaptureError {
    let code = err.code().0;
    if code == DXGI_ERROR_ACCESS_LOST.0 {
        CaptureError::AccessLost
    } else if is_transient_capture_hresult(code) {
        CaptureError::Transient(format!("{context}: {err}"))
    } else {
        CaptureError::InitFailed(format!("{context}: {err}"))
    }
}

/// DXGI Desktop Duplication (DDA) capture provider: non-elevated, NO yellow border.
/// Supports both SDR (`B8G8R8A8_UNORM`) and Windows HDR (`R16G16B16A16_FLOAT` -> sRGB).
pub struct DxgiDdaCapture {
    device: Option<ID3D11Device>,
    context: Option<ID3D11DeviceContext>,
    duplication: Option<IDXGIOutputDuplication>,
    staging: Option<ID3D11Texture2D>,
    staging_desc: Option<(u32, u32, u32)>,
    output_rect: (i32, i32, u32, u32),
    sdr_white_scale: f32,
}

// SAFETY: DXGI/D3D11 immediate context is owned exclusively by this struct on a single capture thread.
unsafe impl Send for DxgiDdaCapture {}

impl DxgiDdaCapture {
    pub fn new() -> Result<Self, CaptureError> {
        let mut inst = Self {
            device: None,
            context: None,
            duplication: None,
            staging: None,
            staging_desc: None,
            output_rect: (0, 0, 0, 0),
            sdr_white_scale: 3.0,
        };
        inst.init_duplication()?;
        Ok(inst)
    }

    fn init_duplication(&mut self) -> Result<(), CaptureError> {
        unsafe {
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .map_err(|e| map_win_capture_err(&e, "D3D11CreateDevice"))?;

            let device =
                device.ok_or_else(|| CaptureError::InitFailed("null D3D11 device".into()))?;
            let context =
                context.ok_or_else(|| CaptureError::InitFailed("null D3D11 context".into()))?;
            let dxgi_device: IDXGIDevice = device
                .cast()
                .map_err(|e| map_win_capture_err(&e, "IDXGIDevice cast"))?;
            let adapter: IDXGIAdapter = dxgi_device
                .GetAdapter()
                .map_err(|e| map_win_capture_err(&e, "GetAdapter"))?;
            // Pick the monitor output containing FF14 if running on a multi-monitor setup; fallback to output 0.
            let ff14_center = find_ff14_client_rect()
                .map(|(wx, wy, ww, wh)| (wx + (ww as i32) / 2, wy + (wh as i32) / 2));
            let mut chosen_output = None;
            let mut idx = 0u32;
            while let Ok(out) = adapter.EnumOutputs(idx) {
                if let (Some((cx, cy)), Ok(d)) = (ff14_center, out.GetDesc()) {
                    let r = d.DesktopCoordinates;
                    if cx >= r.left && cx < r.right && cy >= r.top && cy < r.bottom {
                        chosen_output = Some(out);
                        break;
                    }
                }
                if chosen_output.is_none() {
                    chosen_output = Some(out);
                }
                idx += 1;
            }
            let output = chosen_output
                .ok_or_else(|| CaptureError::InitFailed("DXGI output not found".into()))?;
            let desc = output
                .GetDesc()
                .map_err(|e| map_win_capture_err(&e, "IDXGIOutput::GetDesc"))?;
            let r = desc.DesktopCoordinates;
            let ow = (r.right - r.left).max(0) as u32;
            let oh = (r.bottom - r.top).max(0) as u32;
            let sdr_white_scale = query_monitor_sdr_white_scale(&desc.DeviceName).unwrap_or(3.0);

            // Prefer IDXGIOutput5::DuplicateOutput1 so Windows HDR displays return scRGB fp16
            // (which we accurately normalize back to SDR sRGB) while SDR displays stay B8G8R8A8.
            let supported_formats = [DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_B8G8R8A8_UNORM];
            let dup = if let Ok(output5) = output.cast::<IDXGIOutput5>() {
                match output5.DuplicateOutput1(&device, 0, &supported_formats) {
                    Ok(d) => d,
                    Err(e) if is_transient_capture_hresult(e.code().0) => {
                        return Err(map_win_capture_err(&e, "DuplicateOutput1"));
                    }
                    Err(e) => {
                        tracing::warn!(
                            "DuplicateOutput1 failed ({e}), falling back to DuplicateOutput"
                        );
                        let output1: IDXGIOutput1 = output
                            .cast()
                            .map_err(|e| map_win_capture_err(&e, "IDXGIOutput1 cast"))?;
                        output1
                            .DuplicateOutput(&device)
                            .map_err(|e| map_win_capture_err(&e, "DuplicateOutput"))?
                    }
                }
            } else {
                let output1: IDXGIOutput1 = output
                    .cast()
                    .map_err(|e| map_win_capture_err(&e, "IDXGIOutput1 cast"))?;
                output1
                    .DuplicateOutput(&device)
                    .map_err(|e| map_win_capture_err(&e, "DuplicateOutput"))?
            };

            self.device = Some(device);
            self.context = Some(context);
            self.duplication = Some(dup);
            self.staging = None;
            self.staging_desc = None;
            self.output_rect = (r.left, r.top, ow, oh);
            self.sdr_white_scale = sdr_white_scale;
            Ok(())
        }
    }
}

impl ScreenCaptureProvider for DxgiDdaCapture {
    fn mode(&self) -> CaptureMode {
        CaptureMode::DxgiDda
    }

    fn reset(&mut self) -> Result<(), CaptureError> {
        self.duplication = None;
        self.staging = None;
        self.init_duplication()
    }

    fn capture_frame(&mut self) -> Result<Option<CapturedFrame>, CaptureError> {
        if self.duplication.is_none() {
            self.init_duplication()?;
        }
        // If FF14 appeared on (or moved to) a different monitor after auto-start, rebind DXGI to FF14's monitor.
        if let Some((wx, wy, ww, wh)) = find_ff14_client_rect() {
            let cx = wx + (ww as i32) / 2;
            let cy = wy + (wh as i32) / 2;
            let (ox, oy, ow, oh) = self.output_rect;
            if ow > 0
                && oh > 0
                && (cx < ox || cx >= ox + ow as i32 || cy < oy || cy >= oy + oh as i32)
            {
                let _ = self.reset();
            }
        }
        unsafe {
            let dup = self.duplication.as_ref().unwrap();
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource = None;
            match dup.AcquireNextFrame(100, &mut info, &mut resource) {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
                Err(e) => {
                    let mapped = map_win_capture_err(&e, "AcquireNextFrame");
                    if mapped.is_transient() {
                        self.duplication = None;
                        self.staging = None;
                    }
                    return Err(mapped);
                }
            }

            // Skip unpresented empty initial frame (LastPresentTime == 0 produces an all-zero buffer).
            if info.LastPresentTime == 0 && info.AccumulatedFrames == 0 {
                let _ = dup.ReleaseFrame();
                return Ok(None);
            }

            let tex: ID3D11Texture2D = match resource.and_then(|r| r.cast().ok()) {
                Some(t) => t,
                None => {
                    let _ = dup.ReleaseFrame();
                    return Ok(None);
                }
            };

            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            let device = self.device.as_ref().unwrap();
            let context = self.context.as_ref().unwrap();

            let cur_key = (desc.Width, desc.Height, desc.Format.0 as u32);
            if self.staging.is_none() || self.staging_desc != Some(cur_key) {
                let mut sdesc = desc;
                sdesc.Usage = D3D11_USAGE_STAGING;
                sdesc.BindFlags = 0;
                sdesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                sdesc.MiscFlags = 0;
                let mut stg = None;
                if let Err(e) = device.CreateTexture2D(&sdesc, None, Some(&mut stg)) {
                    let _ = dup.ReleaseFrame();
                    let mapped = map_win_capture_err(&e, "CreateTexture2D");
                    if mapped.is_transient() {
                        self.duplication = None;
                        self.staging = None;
                    }
                    return Err(mapped);
                }
                self.staging = stg;
                self.staging_desc = Some(cur_key);
            }

            let staging = self.staging.as_ref().unwrap();
            context.CopyResource(staging, &tex);
            let _ = dup.ReleaseFrame();

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if let Err(e) = context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) {
                let mapped_err = map_win_capture_err(&e, "Map");
                if mapped_err.is_transient() {
                    self.duplication = None;
                    self.staging = None;
                }
                return Err(mapped_err);
            }

            // Always anchor capture dimensions to physical GPU texture size (`desc.Width x desc.Height`)
            // so DPI virtualization can never crop a 4K frame down to 2560x1440.
            let (ox, oy, _, _) = self.output_rect;
            let ow = desc.Width;
            let oh = desc.Height;
            let (cx, cy, cw, ch) = match find_ff14_client_rect() {
                Some((wx, wy, ww, wh)) => {
                    let rx = (wx - ox).clamp(0, ow as i32) as u32;
                    let ry = (wy - oy).clamp(0, oh as i32) as u32;
                    let rw = ww.min(ow.saturating_sub(rx));
                    let rh = wh.min(oh.saturating_sub(ry));
                    if rw >= 640 && rh >= 360 {
                        (rx, ry, rw, rh)
                    } else {
                        (0, 0, ow, oh)
                    }
                }
                None => (0, 0, ow, oh),
            };

            let mut rgb = RgbImage::new(cw, ch);
            let base_ptr = mapped.pData as *const u8;
            let pitch = mapped.RowPitch as usize;
            if desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT {
                let lut = srgb_lut();
                let inv_white = 4095.0 / self.sdr_white_scale.max(1.0);
                for y in 0..ch {
                    let row_ptr = base_ptr.add((cy + y) as usize * pitch);
                    for x in 0..cw {
                        let px = row_ptr.add((cx + x) as usize * 8);
                        let r_h = u16::from_le_bytes([*px, *px.add(1)]);
                        let g_h = u16::from_le_bytes([*px.add(2), *px.add(3)]);
                        let b_h = u16::from_le_bytes([*px.add(4), *px.add(5)]);
                        let ri = (f16_to_f32(r_h) * inv_white).clamp(0.0, 4095.0) as usize;
                        let gi = (f16_to_f32(g_h) * inv_white).clamp(0.0, 4095.0) as usize;
                        let bi = (f16_to_f32(b_h) * inv_white).clamp(0.0, 4095.0) as usize;
                        rgb.put_pixel(x, y, image::Rgb([lut[ri], lut[gi], lut[bi]]));
                    }
                }
            } else {
                for y in 0..ch {
                    let row_ptr = base_ptr.add((cy + y) as usize * pitch);
                    for x in 0..cw {
                        let px = row_ptr.add((cx + x) as usize * 4);
                        // BGRA -> RGB
                        rgb.put_pixel(x, y, image::Rgb([*px.add(2), *px.add(1), *px]));
                    }
                }
            }
            context.Unmap(staging, 0);

            Ok(Some(CapturedFrame {
                image: rgb,
                captured_at: Utc::now(),
                mode: CaptureMode::DxgiDda,
            }))
        }
    }
}

/// Real Windows.Graphics.Capture (WGC) provider capturing the FF14 window directly via WinRT.
/// Window-isolated (unaffected by overlapping windows or multi-GPU DDA issues); never delegates to DXGI DDA.
pub struct WgcFallbackCapture {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt_device: IDirect3DDevice,
    hwnd: Option<HWND>,
    _item: Option<GraphicsCaptureItem>,
    frame_pool: Option<Direct3D11CaptureFramePool>,
    session: Option<GraphicsCaptureSession>,
    staging: Option<ID3D11Texture2D>,
    staging_dims: (u32, u32),
    last_size: SizeInt32,
}

// SAFETY: Owned exclusively by a single capture thread.
unsafe impl Send for WgcFallbackCapture {}

impl WgcFallbackCapture {
    pub fn new() -> Result<Self, CaptureError> {
        unsafe {
            // Initialize WinRT on this thread (ignore RPC_E_CHANGED_MODE if already initialized).
            let _ = RoInitialize(RO_INIT_MULTITHREADED);

            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .map_err(|e| CaptureError::InitFailed(format!("WGC D3D11 init failed: {e}")))?;

            let device =
                device.ok_or_else(|| CaptureError::InitFailed("null WGC D3D11 device".into()))?;
            let context =
                context.ok_or_else(|| CaptureError::InitFailed("null WGC D3D11 context".into()))?;
            let dxgi_device: IDXGIDevice = device
                .cast()
                .map_err(|e| CaptureError::InitFailed(format!("WGC IDXGIDevice cast: {e}")))?;
            let inspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device)
                .map_err(|e| CaptureError::InitFailed(format!("WGC WinRT device wrap: {e}")))?;
            let winrt_device: IDirect3DDevice = inspectable
                .cast()
                .map_err(|e| CaptureError::InitFailed(format!("WGC IDirect3DDevice cast: {e}")))?;

            Ok(Self {
                device,
                context,
                winrt_device,
                hwnd: None,
                _item: None,
                frame_pool: None,
                session: None,
                staging: None,
                staging_dims: (0, 0),
                last_size: SizeInt32 {
                    Width: 0,
                    Height: 0,
                },
            })
        }
    }

    fn close_session(&mut self) {
        if let Some(sess) = self.session.take() {
            let _ = sess.Close();
        }
        if let Some(pool) = self.frame_pool.take() {
            let _ = pool.Close();
        }
        self._item = None;
        self.hwnd = None;
        self.staging = None;
        self.staging_dims = (0, 0);
    }

    fn ensure_attached(&mut self) -> Result<(), CaptureError> {
        if let Some(hwnd) = self.hwnd {
            if unsafe { IsWindow(hwnd).as_bool() } && self.frame_pool.is_some() {
                return Ok(());
            }
            self.close_session();
        }

        let hwnd = find_ff14_hwnd().ok_or(CaptureError::WindowNotFound)?;
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| CaptureError::Unsupported(format!("WGC interop unavailable: {e}")))?;
        let item: GraphicsCaptureItem = unsafe {
            interop.CreateForWindow(hwnd).map_err(|e| {
                self.close_session();
                map_win_capture_err(&e, "WGC CreateForWindow")
            })?
        };
        let size = item.Size().map_err(|e| {
            self.close_session();
            map_win_capture_err(&e, "WGC item.Size")
        })?;
        if size.Width < 320 || size.Height < 240 {
            return Err(CaptureError::WindowNotFound);
        }

        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &self.winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )
        .map_err(|e| {
            self.close_session();
            map_win_capture_err(&e, "WGC CreateFreeThreaded")
        })?;
        let session = pool.CreateCaptureSession(&item).map_err(|e| {
            self.close_session();
            map_win_capture_err(&e, "WGC CreateCaptureSession")
        })?;
        let _ = session.SetIsCursorCaptureEnabled(false);
        session.StartCapture().map_err(|e| {
            self.close_session();
            map_win_capture_err(&e, "WGC StartCapture")
        })?;

        self.hwnd = Some(hwnd);
        self._item = Some(item);
        self.frame_pool = Some(pool);
        self.session = Some(session);
        self.last_size = size;
        Ok(())
    }
}

impl Drop for WgcFallbackCapture {
    fn drop(&mut self) {
        self.close_session();
    }
}

impl ScreenCaptureProvider for WgcFallbackCapture {
    fn mode(&self) -> CaptureMode {
        CaptureMode::Wgc
    }

    fn capture_frame(&mut self) -> Result<Option<CapturedFrame>, CaptureError> {
        self.ensure_attached()?;

        // Drain to the freshest frame available in the 2-buffer pool (poll briefly if first frame is still arriving)
        let mut latest_frame = None;
        for attempt in 0..8 {
            let pool = self
                .frame_pool
                .as_ref()
                .ok_or(CaptureError::WindowNotFound)?;
            match pool.TryGetNextFrame() {
                Ok(f) => {
                    latest_frame = Some(f);
                    // Drain one more if queued so we get the newest frame
                    if let Ok(f2) = pool.TryGetNextFrame() {
                        latest_frame = Some(f2);
                    }
                    break;
                }
                Err(_) => {
                    if attempt == 7 {
                        return Ok(None);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
        }

        let Some(frame) = latest_frame else {
            return Ok(None);
        };

        let content_size = frame
            .ContentSize()
            .map_err(|e| CaptureError::InitFailed(format!("WGC ContentSize: {e}")))?;
        if content_size.Width != self.last_size.Width
            || content_size.Height != self.last_size.Height
        {
            if let Some(pool) = self.frame_pool.as_ref() {
                let _ = pool.Recreate(
                    &self.winrt_device,
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    2,
                    content_size,
                );
            }
            self.last_size = content_size;
            self.staging = None;
        }

        let surface = frame
            .Surface()
            .map_err(|e| CaptureError::InitFailed(format!("WGC Surface: {e}")))?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast().map_err(|e| {
            CaptureError::InitFailed(format!("WGC IDirect3DDxgiInterfaceAccess: {e}"))
        })?;
        let tex: ID3D11Texture2D = unsafe {
            access.GetInterface().map_err(|e| {
                CaptureError::InitFailed(format!("WGC GetInterface<Texture2D>: {e}"))
            })?
        };

        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            let cw = (content_size.Width.max(1) as u32).min(desc.Width);
            let ch = (content_size.Height.max(1) as u32).min(desc.Height);

            if self.staging.is_none() || self.staging_dims != (desc.Width, desc.Height) {
                let mut sdesc = desc;
                sdesc.Usage = D3D11_USAGE_STAGING;
                sdesc.BindFlags = 0;
                sdesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                sdesc.MiscFlags = 0;
                let mut stg = None;
                self.device
                    .CreateTexture2D(&sdesc, None, Some(&mut stg))
                    .map_err(|e| CaptureError::InitFailed(format!("WGC staging texture: {e}")))?;
                self.staging = stg;
                self.staging_dims = (desc.Width, desc.Height);
            }

            let staging = self.staging.as_ref().unwrap();
            self.context.CopyResource(staging, &tex);

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| CaptureError::InitFailed(format!("WGC Map: {e}")))?;

            let mut rgb = RgbImage::new(cw, ch);
            let base_ptr = mapped.pData as *const u8;
            let pitch = mapped.RowPitch as usize;
            for y in 0..ch {
                let row_ptr = base_ptr.add(y as usize * pitch);
                for x in 0..cw {
                    let px = row_ptr.add(x as usize * 4);
                    // BGRA -> RGB
                    rgb.put_pixel(x, y, image::Rgb([*px.add(2), *px.add(1), *px]));
                }
            }
            self.context.Unmap(staging, 0);

            Ok(Some(CapturedFrame {
                image: rgb,
                captured_at: Utc::now(),
                mode: CaptureMode::Wgc,
            }))
        }
    }

    fn reset(&mut self) -> Result<(), CaptureError> {
        self.close_session();
        Ok(())
    }
}

/// WinRT `Windows.Media.Ocr` (Japanese language pack) adapter for `TextOcrProvider`.
pub struct WinRtOcrProvider {
    engine: OcrEngine,
}

unsafe impl Send for WinRtOcrProvider {}
unsafe impl Sync for WinRtOcrProvider {}

impl WinRtOcrProvider {
    pub fn new_japanese() -> Result<Self, String> {
        let lang = Language::CreateLanguage(&HSTRING::from("ja")).map_err(|e| e.to_string())?;
        let engine = OcrEngine::TryCreateFromLanguage(&lang).map_err(|e| e.to_string())?;
        Ok(Self { engine })
    }
}

impl TextOcrProvider for WinRtOcrProvider {
    fn recognize_words(&self, gray: &GrayImage) -> Result<Vec<OcrWord>, String> {
        let (w, h) = gray.dimensions();
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for p in gray.pixels() {
            let v = p.0[0];
            bgra.extend_from_slice(&[v, v, v, 255]);
        }
        let writer = DataWriter::new().map_err(|e| e.to_string())?;
        writer.WriteBytes(&bgra).map_err(|e| e.to_string())?;
        let buf = writer.DetachBuffer().map_err(|e| e.to_string())?;
        let sb = SoftwareBitmap::CreateCopyFromBuffer(
            &buf,
            BitmapPixelFormat::Bgra8,
            w as i32,
            h as i32,
        )
        .map_err(|e| e.to_string())?;
        let res = self
            .engine
            .RecognizeAsync(&sb)
            .map_err(|e| e.to_string())?
            .get()
            .map_err(|e| e.to_string())?;

        let mut out = Vec::new();
        let lines = res.Lines().map_err(|e| e.to_string())?;
        for i in 0..lines.Size().map_err(|e| e.to_string())? {
            let line = lines.GetAt(i).map_err(|e| e.to_string())?;
            let words = line.Words().map_err(|e| e.to_string())?;
            for j in 0..words.Size().map_err(|e| e.to_string())? {
                let word = words.GetAt(j).map_err(|e| e.to_string())?;
                let rect = word.BoundingRect().map_err(|e| e.to_string())?;
                out.push(OcrWord {
                    text: word.Text().map_err(|e| e.to_string())?.to_string(),
                    x: rect.X,
                    y: rect.Y,
                    w: rect.Width,
                    h: rect.Height,
                });
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_transient_capture_hresult_classifies_lock_and_display_events() {
        for code in [
            0x8007_0005u32 as i32, // E_ACCESSDENIED
            0x887A_0026u32 as i32, // DXGI_ERROR_ACCESS_LOST
            0x887A_0028u32 as i32, // DXGI_ERROR_SESSION_DISCONNECTED
            0x887A_0022u32 as i32, // DXGI_ERROR_NOT_CURRENTLY_AVAILABLE
            0x887A_0025u32 as i32, // DXGI_ERROR_MODE_CHANGE_IN_PROGRESS
            0x887A_0005u32 as i32, // DXGI_ERROR_DEVICE_REMOVED
            0x887A_0007u32 as i32, // DXGI_ERROR_DEVICE_RESET
        ] {
            assert!(
                is_transient_capture_hresult(code),
                "expected 0x{:08X} to be transient",
                code as u32
            );
        }
        assert!(!is_transient_capture_hresult(0x8000_4005u32 as i32)); // E_FAIL
        assert!(!is_transient_capture_hresult(0x8007_0057u32 as i32)); // E_INVALIDARG
    }

    #[test]
    fn test_hdr_f16_and_srgb_conversion_math() {
        // 0x3C00 = 1.0f16, 0x4200 = 3.0f16
        assert!((f16_to_f32(0x3C00) - 1.0).abs() < 1e-4);
        assert!((f16_to_f32(0x4200) - 3.0).abs() < 1e-4);
        assert_eq!(linear_to_srgb_u8(0.0), 0);
        assert_eq!(linear_to_srgb_u8(1.0), 255);
        // sRGB 232/255 (~0.91) -> linear ~0.807 -> * 3.0 = 2.42 -> / 3.0 -> 232
        let lin_parch = ((232.0f32 / 255.0 + 0.055) / 1.055).powf(2.4);
        assert_eq!(linear_to_srgb_u8(lin_parch), 232);
    }

    #[test]
    fn test_dxgi_live_capture_format_probe() {
        let mut cap = DxgiDdaCapture::new().expect("DXGI init");
        eprintln!(
            "DXGI probe: output_rect={:?} sdr_white_scale={}",
            cap.output_rect, cap.sdr_white_scale
        );
        for attempt in 0..10 {
            match cap.capture_frame() {
                Ok(Some(f)) => {
                    let mut rs: Vec<u8> = f.image.pixels().step_by(32).map(|p| p[0]).collect();
                    let mut gs: Vec<u8> = f.image.pixels().step_by(32).map(|p| p[1]).collect();
                    let mut bs: Vec<u8> = f.image.pixels().step_by(32).map(|p| p[2]).collect();
                    rs.sort_unstable();
                    gs.sort_unstable();
                    bs.sort_unstable();
                    let n = rs.len();
                    let mx = *rs.last().unwrap_or(&0);
                    eprintln!(
                        "DXGI frame attempt={attempt}: dim={:?} staging_desc={:?} R(p50={},p90={},p99={},p999={},max={}) G_p99={} B_p99={}",
                        f.image.dimensions(),
                        cap.staging_desc,
                        rs[n / 2],
                        rs[(n * 9) / 10],
                        rs[(n * 99) / 100],
                        rs[(n * 999) / 1000],
                        mx,
                        gs[(n * 99) / 100],
                        bs[(n * 99) / 100],
                    );
                    if mx > 0 {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(120));
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
                Err(e) => {
                    eprintln!("DXGI err: {e}");
                    break;
                }
            }
        }
    }
}
