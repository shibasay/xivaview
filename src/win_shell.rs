//! Windows Shell thumbnail extraction and WIC decoding helpers for `ViXmodoki`.
//!
//! Everything in this module is a thin wrapper around Win32 APIs so that the
//! rest of the crate can stay platform agnostic: on non-Windows targets the
//! public entry points simply return an `Err("Windows only")`.

use std::path::Path;

use crate::decoder::{resize_rgba_fast, RgbaImageData};

#[cfg(windows)]
use windows::core::HSTRING;
#[cfg(windows)]
use windows::Win32::Foundation::{GENERIC_READ, SIZE};
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, HDC, HGDIOBJ, ReleaseDC,
};
#[cfg(windows)]
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICBitmapDecoder, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
#[cfg(windows)]
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
#[cfg(windows)]
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SHCreateMemStream, SIIGBF_RESIZETOFIT,
    SIIGBF_THUMBNAILONLY,
};

/// RAII guard around a device context obtained from `GetDC`.
#[cfg(windows)]
struct HdcGuard(HDC);

#[cfg(windows)]
impl Drop for HdcGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseDC(None, self.0);
        }
    }
}

/// RAII wrapper around an `HBITMAP` obtained from Win32.
#[cfg(windows)]
struct OwnedHbitmap(HBITMAP);

#[cfg(windows)]
impl Drop for OwnedHbitmap {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(self.0.0));
        }
    }
}

/// Guard that initializes the COM single-threaded apartment for the current
/// thread, and tears it down again when dropped.
pub struct ComStaGuard {
    initialized: bool,
}

impl ComStaGuard {
    /// Initializes COM (STA) unless it is already initialized in an
    /// incompatible mode (e.g. MTA).
    #[must_use]
    pub fn init() -> Self {
        #[cfg(windows)]
        unsafe {
            let res = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            Self {
                initialized: res.is_ok(),
            }
        }
        #[cfg(not(windows))]
        {
            Self { initialized: false }
        }
    }
}

impl Drop for ComStaGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            if self.initialized {
                CoUninitialize();
            }
        }
    }
}

/// Extracts a thumbnail for `path` using the Windows Shell thumbnail provider.
///
/// Supports images, videos (MP4/MKV/WEBM/MOV/etc.), and OS-installed codecs.
pub fn extract_shell_thumbnail(path: &Path, max_dim: u32) -> Result<RgbaImageData, String> {
    #[cfg(windows)]
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(&HSTRING::from(path), None)
                .map_err(|e| format!("SHCreateItemFromParsingName failed: {}", e))?;

        let hbmp = OwnedHbitmap(
            factory
                .GetImage(
                    SIZE {
                        cx: max_dim as i32,
                        cy: max_dim as i32,
                    },
                    SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY,
                )
                .map_err(|e| format!("IShellItemImageFactory::GetImage failed: {}", e))?,
        );

        let mut bmp = BITMAP::default();
        let written = GetObjectW(
            HGDIOBJ(hbmp.0.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut bmp as *mut BITMAP).cast()),
        );
        if written == 0 {
            return Err("GetObjectW failed to read the bitmap header".to_string());
        }

        let w = bmp.bmWidth;
        let h = bmp.bmHeight;
        if w <= 0 || h <= 0 {
            return Err(format!("invalid bitmap dimensions: {}x{}", w, h));
        }

        let w_usize = w as usize;
        let h_usize = h as usize;
        let mut bgra = vec![0u8; w_usize * h_usize * 4];

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                // Negative height => top-down DIB.
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            bmiColors: Default::default(),
        };

        let hdc = HdcGuard(GetDC(None));
        let copied = GetDIBits(
            hdc.0,
            hbmp.0,
            0,
            h as u32,
            Some(bgra.as_mut_ptr().cast()),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        if copied == 0 {
            return Err("GetDIBits failed to fetch bitmap bits".to_string());
        }

        // GDI hands us BGRA; the crate-wide representation is straight RGBA8.
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
        }

        // GDI frequently leaves the alpha channel at zero for opaque bitmaps.
        if !bgra.is_empty() && bgra.chunks_exact(4).all(|px| px[3] == 0) {
            for px in bgra.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }

        resize_rgba_fast(
            RgbaImageData {
                width: w as u32,
                height: h as u32,
                rgba: bgra,
            },
            max_dim,
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (path, max_dim);
        Err("Windows only".to_string())
    }
}

/// Decodes the first frame of the image at `path` using WIC (e.g. HEIC/AVIF).
pub fn decode_wic_from_file(path: &Path, max_dim: u32) -> Result<RgbaImageData, String> {
    #[cfg(windows)]
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("failed to create WIC imaging factory: {}", e))?;

        let decoder: IWICBitmapDecoder = factory
            .CreateDecoderFromFilename(
                &HSTRING::from(path),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .map_err(|e| format!("WIC CreateDecoderFromFilename failed: {}", e))?;

        decode_wic_decoder(&factory, &decoder, max_dim)
    }
    #[cfg(not(windows))]
    {
        let _ = (path, max_dim);
        Err("Windows only".to_string())
    }
}

/// Decodes the first frame of an in-memory image using WIC.
pub fn decode_wic_from_bytes(bytes: &[u8], max_dim: u32) -> Result<RgbaImageData, String> {
    #[cfg(windows)]
    unsafe {
        let stream = SHCreateMemStream(Some(bytes))
            .ok_or_else(|| "failed to create in-memory stream".to_string())?;

        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("failed to create WIC imaging factory: {}", e))?;

        let decoder: IWICBitmapDecoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .map_err(|e| format!("WIC CreateDecoderFromStream failed: {}", e))?;

        decode_wic_decoder(&factory, &decoder, max_dim)
    }
    #[cfg(not(windows))]
    {
        let _ = (bytes, max_dim);
        Err("Windows only".to_string())
    }
}

#[cfg(windows)]
fn decode_wic_decoder(
    factory: &IWICImagingFactory,
    decoder: &IWICBitmapDecoder,
    max_dim: u32,
) -> Result<RgbaImageData, String> {
    unsafe {
        let frame = decoder
            .GetFrame(0)
            .map_err(|e| format!("failed to get WIC frame 0: {}", e))?;

        let mut w = 0u32;
        let mut h = 0u32;
        frame
            .GetSize(&mut w, &mut h)
            .map_err(|e| format!("failed to query WIC frame size: {}", e))?;

        if w == 0 || h == 0 {
            return Err(format!("WIC frame reports zero dimensions: {}x{}", w, h));
        }

        let converter = factory
            .CreateFormatConverter()
            .map_err(|e| format!("failed to create WIC format converter: {}", e))?;

        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppRGBA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .map_err(|e| format!("failed to initialize WIC format converter: {}", e))?;

        let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
        converter
            .CopyPixels(std::ptr::null(), w * 4, &mut rgba)
            .map_err(|e| format!("failed to copy WIC pixels: {}", e))?;

        resize_rgba_fast(
            RgbaImageData {
                width: w,
                height: h,
                rgba,
            },
            max_dim,
        )
    }
}
