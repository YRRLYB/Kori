use crate::wide_null;
use std::path::PathBuf;
use windows::core::PCWSTR;
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeMedianCut,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETDESKWALLPAPER};

#[derive(Debug, Clone)]
pub struct WallpaperGrid {
    pub cols: u32,
    pub rows: u32,
    pub rgb: Vec<[f32; 3]>,
    pub luma: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct WallpaperPalette {
    pub path: String,
    pub is_dark: bool,
    pub accent_rgb: [f32; 3],
    pub ambient_rgb: [f32; 3],
    pub grid: WallpaperGrid,
}

pub fn current_wallpaper_path() -> Option<String> {
    let mut buf = [0u16; 520];
    unsafe {
        if SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr() as _),
            Default::default(),
        )
        .is_ok()
        {
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            if len > 0 {
                let s = String::from_utf16_lossy(&buf[..len]);
                if std::path::Path::new(&s).exists() {
                    return Some(s);
                }
            }
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        let fallback = PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Themes")
            .join("TranscodedWallpaper");
        if fallback.exists() {
            return Some(fallback.to_string_lossy().to_string());
        }
    }
    None
}

/// Fast, zero-blur wallpaper sampling (96x54) to extract brightness,
/// harmonious accent/ambient color, and the spatial luma grid for optical frost veil.
pub fn sample_wallpaper_palette() -> Option<WallpaperPalette> {
    let path = current_wallpaper_path()?;
    let wide = wide_null(&path);
    const W: u32 = 96;
    const H: u32 = 54;

    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(&frame, W, H, WICBitmapInterpolationModeFant)
            .ok()?;
        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &scaler,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )
            .ok()?;

        let mut bgra = vec![0u8; (W * H * 4) as usize];
        converter
            .CopyPixels(std::ptr::null(), W * 4, &mut bgra)
            .ok()?;

        let (is_dark, accent_rgb, ambient_rgb, grid) = analyze_palette(&bgra, W, H);
        Some(WallpaperPalette {
            path,
            is_dark,
            accent_rgb,
            ambient_rgb,
            grid,
        })
    }
}

fn analyze_palette(bgra: &[u8], cols: u32, rows: u32) -> (bool, [f32; 3], [f32; 3], WallpaperGrid) {
    let n_cells = (cols * rows) as usize;
    let mut rgb = Vec::with_capacity(n_cells);
    let mut luma_vec = Vec::with_capacity(n_cells);
    let mut sum_r = 0.0f64;
    let mut sum_g = 0.0f64;
    let mut sum_b = 0.0f64;
    let mut sum_luma = 0.0f64;
    let mut acc_r = 0.0f64;
    let mut acc_g = 0.0f64;
    let mut acc_b = 0.0f64;
    let mut acc_w = 0.0f64;
    let mut count = 0u64;

    for px in bgra.chunks_exact(4).take(n_cells) {
        let b = px[0] as f64 / 255.0;
        let g = px[1] as f64 / 255.0;
        let r = px[2] as f64 / 255.0;
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;

        rgb.push([r as f32, g as f32, b as f32]);
        luma_vec.push(luma as f32);

        sum_r += r;
        sum_g += g;
        sum_b += b;
        sum_luma += luma;
        count += 1;

        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let sat = if max_c > 0.01 { (max_c - min_c) / max_c } else { 0.0 };
        if sat > 0.18 && luma > 0.12 && luma < 0.88 {
            let w = sat * (1.0 - (luma - 0.5).abs());
            acc_r += r * w;
            acc_g += g * w;
            acc_b += b * w;
            acc_w += w;
        }
    }

    let n = count.max(1) as f64;
    let avg_luma = sum_luma / n;
    let ambient = [
        (sum_r / n) as f32,
        (sum_g / n) as f32,
        (sum_b / n) as f32,
    ];
    let accent = if acc_w > 0.01 {
        [
            (acc_r / acc_w) as f32,
            (acc_g / acc_w) as f32,
            (acc_b / acc_w) as f32,
        ]
    } else {
        [0.24, 0.56, 0.76]
    };
    (
        avg_luma < 0.54,
        accent,
        ambient,
        WallpaperGrid {
            cols,
            rows,
            rgb,
            luma: luma_vec,
        },
    )
}
