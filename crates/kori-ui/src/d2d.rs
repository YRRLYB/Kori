use kori_core::{Rgba, Theme};
use kori_shell::icons::DecodedImage;
use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::ManuallyDrop;
use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
    D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
    ID2D1SolidColorBrush, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_BUFFER_PRECISION_8BPC_UNORM,
    D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED, D2D1_COLOR_SPACE_SRGB,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_0,
    D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_RANGE, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_EMERGENCY_BREAK, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, DXGI_PRESENT,
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

#[inline]
pub fn d2d_color(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

#[inline]
pub fn rect_f(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

#[inline]
pub fn round_rect_f(x: f32, y: f32, w: f32, h: f32, r: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect_f(x, y, w, h),
        radiusX: r,
        radiusY: r,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextStyleId {
    CardTitle = 1,
    CardMeta = 2,
    ListTitle = 3,
    ListMeta = 4,
    PreviewTitle = 5,
    HeroTitle = 6,
    FloatTitle = 7,
    FocusLabel = 8,
}

pub struct TextFormats {
    pub search: IDWriteTextFormat,
    pub chip: IDWriteTextFormat,
    pub section: IDWriteTextFormat,
    pub card_title: IDWriteTextFormat,
    pub card_meta: IDWriteTextFormat,
    pub list_title: IDWriteTextFormat,
    pub list_sub: IDWriteTextFormat,
    pub list_meta: IDWriteTextFormat,
    pub badge: IDWriteTextFormat,
    pub float_sub: IDWriteTextFormat,
    pub preview_title: IDWriteTextFormat,
    pub preview_body: IDWriteTextFormat,
    pub hero_title: IDWriteTextFormat,
    pub hero_title_left: IDWriteTextFormat,
    pub float_title: IDWriteTextFormat,
    pub focus_label: IDWriteTextFormat,
    pub status: IDWriteTextFormat,
}

pub struct GpuTarget {
    pub _d3d_device: ID3D11Device,
    pub _d2d_device: ID2D1Device,
    pub ctx: ID2D1DeviceContext,
    pub swap_chain: IDXGISwapChain1,
    pub dcomp_device: IDCompositionDevice,
    pub _dcomp_target: IDCompositionTarget,
    pub _dcomp_visual: IDCompositionVisual,
    pub target_bitmap: Option<ID2D1Bitmap1>,
    pub brush: ID2D1SolidColorBrush,
    pub width_px: u32,
    pub height_px: u32,
}

pub struct D2dContext {
    pub d2d_factory: ID2D1Factory1,
    pub dwrite_factory: IDWriteFactory,
    pub gpu: Option<GpuTarget>,
    pub formats: TextFormats,
    pub icons: HashMap<String, ID2D1Bitmap1>,
    pub preview_bitmap: Option<(String, ID2D1Bitmap1)>,
    pub veil_bitmap: Option<ID2D1Bitmap1>,
    pub shadow_bitmap: Option<ID2D1Bitmap1>,
    pub bloom_bitmap: Option<ID2D1Bitmap1>,
    pub haze_bitmap: Option<ID2D1Bitmap1>,
    pub rule_bitmap: Option<ID2D1Bitmap1>,
    cached_theme_sig: Option<(u32, u32, u32)>,
    text_cache: RefCell<HashMap<u64, IDWriteTextLayout>>,
    width_cache: RefCell<HashMap<u64, f32>>,
    overflow_cache: RefCell<HashMap<u64, bool>>,
}

impl D2dContext {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let d2d_factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                    .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;
            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;

            let formats = create_formats(&dwrite_factory)?;
            Ok(Self {
                d2d_factory,
                dwrite_factory,
                gpu: None,
                formats,
                icons: HashMap::new(),
                preview_bitmap: None,
                veil_bitmap: None,
                shadow_bitmap: None,
                bloom_bitmap: None,
                haze_bitmap: None,
                rule_bitmap: None,
                cached_theme_sig: None,
                text_cache: RefCell::new(HashMap::new()),
                width_cache: RefCell::new(HashMap::new()),
                overflow_cache: RefCell::new(HashMap::new()),
            })
        }
    }

    pub fn ensure_target(&mut self, hwnd: HWND, width_px: u32, height_px: u32, dpi: f32) -> bool {
        if self.gpu.is_some() {
            return true;
        }
        unsafe {
            let w = width_px.max(1);
            let h = height_px.max(1);

            let feature_levels = [
                D3D_FEATURE_LEVEL_11_1,
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
                D3D_FEATURE_LEVEL_10_0,
            ];
            let mut d3d_device: Option<ID3D11Device> = None;
            if D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut d3d_device),
                None,
                None,
            )
            .is_err()
            {
                let _ = D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut d3d_device),
                    None,
                    None,
                );
            }
            let Some(d3d_device) = d3d_device else {
                return false;
            };

            let Ok(dxgi_device) = d3d_device.cast::<IDXGIDevice>() else {
                return false;
            };
            let Ok(adapter) = dxgi_device.GetAdapter() else {
                return false;
            };
            let Ok(dxgi_factory) = adapter.GetParent::<IDXGIFactory2>() else {
                return false;
            };

            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w,
                Height: h,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let Ok(swap_chain) = dxgi_factory.CreateSwapChainForComposition(&d3d_device, &desc, None) else {
                return false;
            };

            let Ok(d2d_device) = self.d2d_factory.CreateDevice(&dxgi_device) else {
                return false;
            };
            let Ok(ctx) = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) else {
                return false;
            };
            ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let Ok(dcomp_device) = DCompositionCreateDevice::<_, IDCompositionDevice>(&dxgi_device) else {
                return false;
            };
            let Ok(dcomp_target) = dcomp_device.CreateTargetForHwnd(hwnd, true) else {
                return false;
            };
            let Ok(dcomp_visual) = dcomp_device.CreateVisual() else {
                return false;
            };
            if dcomp_visual.SetContent(&swap_chain).is_err()
                || dcomp_target.SetRoot(&dcomp_visual).is_err()
                || dcomp_device.Commit().is_err()
            {
                return false;
            }

            let Ok(brush) = ctx.CreateSolidColorBrush(&d2d_color(Rgba::from_hex(0x162633)), None) else {
                return false;
            };

            let mut gpu = GpuTarget {
                _d3d_device: d3d_device,
                _d2d_device: d2d_device,
                ctx,
                swap_chain,
                dcomp_device,
                _dcomp_target: dcomp_target,
                _dcomp_visual: dcomp_visual,
                target_bitmap: None,
                brush,
                width_px: w,
                height_px: h,
            };
            if !bind_swapchain_bitmap(&mut gpu, dpi) {
                return false;
            }
            if self.shadow_bitmap.is_none() {
                self.shadow_bitmap = build_radial_bitmap(&gpu.ctx, 64, Rgba::new(0.0, 0.0, 0.0, 1.0));
            }
            self.cached_theme_sig = None;
            self.gpu = Some(gpu);
            true
        }
    }

    pub fn resize(&mut self, width_px: u32, height_px: u32, dpi: f32) {
        let Some(gpu) = &mut self.gpu else {
            return;
        };
        let w = width_px.max(1);
        let h = height_px.max(1);
        unsafe {
            gpu.ctx.SetDpi(dpi, dpi);
            if gpu.width_px == w && gpu.height_px == h {
                return;
            }
            gpu.ctx.SetTarget(None);
            gpu.target_bitmap = None;
            if gpu
                .swap_chain
                .ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))
                .is_ok()
            {
                gpu.width_px = w;
                gpu.height_px = h;
                let _ = bind_swapchain_bitmap(gpu, dpi);
                let _ = gpu.dcomp_device.Commit();
            }
        }
    }

    pub fn present(&self) {
        if let Some(gpu) = &self.gpu {
            unsafe {
                let _ = gpu.swap_chain.Present(1, DXGI_PRESENT(0));
            }
        }
    }

    pub fn flush_vsync(&self) {
        unsafe {
            let _ = DwmFlush();
        }
    }

    pub fn sync_theme_bitmaps(&mut self, theme: Theme) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        let sig = (
            rgba_key(theme.bloom_color),
            rgba_key(theme.haze_bg),
            rgba_key(theme.rule_center),
        );
        if self.cached_theme_sig == Some(sig) && self.bloom_bitmap.is_some() {
            return;
        }
        unsafe {
            if self.shadow_bitmap.is_none() {
                self.shadow_bitmap = build_radial_bitmap(&gpu.ctx, 64, Rgba::new(0.0, 0.0, 0.0, 1.0));
            }
            self.bloom_bitmap = build_radial_bitmap(&gpu.ctx, 96, theme.bloom_color);
            self.haze_bitmap = build_radial_bitmap(&gpu.ctx, 96, theme.haze_bg);
            self.rule_bitmap = build_rule_bitmap(&gpu.ctx, theme.rule_edge, theme.rule_center);
        }
        self.cached_theme_sig = Some(sig);
    }

    pub fn draw_shadow_ellipse(&self, cx: f32, cy: f32, rx: f32, ry: f32, alpha: f32) {
        self.draw_tinted_glow(self.shadow_bitmap.as_ref(), cx, cy, rx, ry, alpha);
    }

    pub fn draw_tinted_glow(
        &self,
        bmp: Option<&ID2D1Bitmap1>,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        alpha: f32,
    ) {
        let (Some(gpu), Some(bmp)) = (&self.gpu, bmp) else {
            return;
        };
        if alpha <= 0.005 || rx <= 0.5 || ry <= 0.5 {
            return;
        }
        let dest = D2D_RECT_F {
            left: cx - rx,
            top: cy - ry,
            right: cx + rx,
            bottom: cy + ry,
        };
        unsafe {
            gpu.ctx.DrawBitmap(
                bmp,
                Some(&dest),
                alpha.clamp(0.0, 1.0),
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
        }
    }

    pub fn draw_cached_glow_rule(&self, rect: D2D_RECT_F, alpha: f32) {
        let (Some(gpu), Some(bmp)) = (&self.gpu, &self.rule_bitmap) else {
            return;
        };
        if alpha <= 0.01 {
            return;
        }
        unsafe {
            gpu.ctx.DrawBitmap(
                bmp,
                Some(&rect),
                alpha.clamp(0.0, 1.0),
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
        }
    }

    pub fn commit(&self) {
        if let Some(gpu) = &self.gpu {
            unsafe {
                let _ = gpu.dcomp_device.Commit();
            }
        }
    }

    pub fn upload_icon(&mut self, img: &DecodedImage) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        if let Some(bmp) = unsafe { create_d2d_bitmap(&gpu.ctx, img.width, img.height, &img.bgra) } {
            self.icons.insert(img.path_key.clone(), bmp);
        }
    }

    pub fn upload_preview(&mut self, img: &DecodedImage) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        if let Some(bmp) = unsafe { create_d2d_bitmap(&gpu.ctx, img.width, img.height, &img.bgra) } {
            self.preview_bitmap = Some((img.path_key.clone(), bmp));
        }
    }

    pub fn upload_veil(&mut self, width: u32, height: u32, bgra: &[u8]) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        if bgra.len() < (width * height * 4) as usize {
            return;
        }
        self.veil_bitmap = unsafe { create_d2d_bitmap(&gpu.ctx, width, height, bgra) };
    }

    pub fn brush_with(&self, color: Rgba) -> Option<&ID2D1SolidColorBrush> {
        let gpu = self.gpu.as_ref()?;
        unsafe {
            gpu.brush.SetColor(&d2d_color(color));
        }
        Some(&gpu.brush)
    }

    pub fn draw_text(
        &self,
        text: &str,
        format: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        color: Rgba,
    ) {
        let (Some(gpu), Some(brush)) = (&self.gpu, self.brush_with(color)) else {
            return;
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            gpu.ctx
                .DrawText(&wide, format, &rect, brush, Default::default(), Default::default());
        }
    }

    pub fn draw_text_clipped(
        &self,
        text: &str,
        format: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        color: Rgba,
    ) {
        let (Some(gpu), Some(brush)) = (&self.gpu, self.brush_with(color)) else {
            return;
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            gpu.ctx.DrawText(
                &wide,
                format,
                &rect,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
        }
    }

    pub fn draw_text_highlighted(
        &self,
        text: &str,
        format: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        base_color: Rgba,
        highlight_color: Rgba,
        ranges: &[(u32, u32)],
    ) {
        if ranges.is_empty() {
            self.draw_text_clipped(text, format, rect, base_color);
            return;
        }
        let Some(gpu) = &self.gpu else {
            return;
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        let total_u16 = wide.len() as u32;
        if total_u16 == 0 {
            return;
        }
        let max_w = (rect.right - rect.left).max(16.0);
        let max_h = (rect.bottom - rect.top).max(16.0);
        unsafe {
            let Ok(layout) = self
                .dwrite_factory
                .CreateTextLayout(&wide, format, max_w, max_h)
            else {
                self.draw_text_clipped(text, format, rect, base_color);
                return;
            };
            if let Ok(hl_brush) = gpu.ctx.CreateSolidColorBrush(&d2d_color(highlight_color), None) {
                for &(start, len) in ranges {
                    if start < total_u16 && len > 0 {
                        let clamped_len = len.min(total_u16 - start);
                        let _ = layout.SetDrawingEffect(
                            &hl_brush,
                            DWRITE_TEXT_RANGE {
                                startPosition: start,
                                length: clamped_len,
                            },
                        );
                    }
                }
            }
            if let Some(base_brush) = self.brush_with(base_color) {
                gpu.ctx.DrawTextLayout(
                    D2D_POINT_2F {
                        x: rect.left,
                        y: rect.top,
                    },
                    &layout,
                    base_brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }
    }

    pub fn measure_wrapped_box(
        &self,
        text: &str,
        format: &IDWriteTextFormat,
        max_w: f32,
    ) -> (f32, f32) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            if let Ok(layout) =
                self.dwrite_factory
                    .CreateTextLayout(&wide, format, max_w.max(32.0), 240.0)
            {
                let mut metrics = Default::default();
                if layout.GetMetrics(&mut metrics).is_ok() {
                    return (
                        metrics.widthIncludingTrailingWhitespace.min(max_w),
                        metrics.height.max(20.0),
                    );
                }
            }
        }
        (max_w.min(220.0), 24.0)
    }

    pub fn draw_text_shadowed(
        &self,
        text: &str,
        format: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        color: Rgba,
        shadow: Rgba,
    ) {
        let s_rect = D2D_RECT_F {
            left: rect.left,
            top: rect.top + 1.1,
            right: rect.right,
            bottom: rect.bottom + 1.1,
        };
        self.draw_text(text, format, s_rect, shadow);
        self.draw_text(text, format, rect, color);
    }

    pub fn draw_text_trimmed_cached(
        &self,
        style: TextStyleId,
        text: &str,
        rect: D2D_RECT_F,
        color: Rgba,
    ) {
        self.draw_text_shadowed_cached(style, text, rect, color, None);
    }

    pub fn draw_horizontal_glow_rule(
        &self,
        rect: D2D_RECT_F,
        edge: Rgba,
        center: Rgba,
        alpha: f32,
    ) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        if alpha <= 0.01 {
            return;
        }
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: d2d_color(edge.with_alpha(0.0)),
            },
            D2D1_GRADIENT_STOP {
                position: 0.14,
                color: d2d_color(edge.with_alpha(edge.a * alpha)),
            },
            D2D1_GRADIENT_STOP {
                position: 0.50,
                color: d2d_color(center.with_alpha(center.a * alpha)),
            },
            D2D1_GRADIENT_STOP {
                position: 0.86,
                color: d2d_color(edge.with_alpha(edge.a * alpha)),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: d2d_color(edge.with_alpha(0.0)),
            },
        ];
        unsafe {
            let Ok(col) = gpu.ctx.CreateGradientStopCollection(
                &stops,
                D2D1_COLOR_SPACE_SRGB,
                D2D1_COLOR_SPACE_SRGB,
                D2D1_BUFFER_PRECISION_8BPC_UNORM,
                D2D1_EXTEND_MODE_CLAMP,
                D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
            ) else {
                return;
            };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: D2D_POINT_2F {
                    x: rect.left,
                    y: rect.top,
                },
                endPoint: D2D_POINT_2F {
                    x: rect.right,
                    y: rect.top,
                },
            };
            if let Ok(brush) = gpu.ctx.CreateLinearGradientBrush(&props, None, &col) {
                gpu.ctx.FillRectangle(&rect, &brush);
            }
        }
    }

    pub fn draw_radial_glow(&self, cx: f32, cy: f32, rx: f32, ry: f32, center_color: Rgba) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        if center_color.a <= 0.005 || rx <= 0.5 || ry <= 0.5 {
            return;
        }
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: d2d_color(center_color),
            },
            D2D1_GRADIENT_STOP {
                position: 0.55,
                color: d2d_color(center_color.with_alpha(center_color.a * 0.35)),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: d2d_color(center_color.with_alpha(0.0)),
            },
        ];
        unsafe {
            let Ok(col) = gpu.ctx.CreateGradientStopCollection(
                &stops,
                D2D1_COLOR_SPACE_SRGB,
                D2D1_COLOR_SPACE_SRGB,
                D2D1_BUFFER_PRECISION_8BPC_UNORM,
                D2D1_EXTEND_MODE_CLAMP,
                D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
            ) else {
                return;
            };
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: D2D_POINT_2F { x: cx, y: cy },
                gradientOriginOffset: D2D_POINT_2F { x: 0.0, y: 0.0 },
                radiusX: rx,
                radiusY: ry,
            };
            if let Ok(brush) = gpu.ctx.CreateRadialGradientBrush(&props, None, &col) {
                gpu.ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx, y: cy },
                        radiusX: rx,
                        radiusY: ry,
                    },
                    &brush,
                );
            }
        }
    }

    fn format_for_style(&self, style: TextStyleId) -> &IDWriteTextFormat {
        match style {
            TextStyleId::CardTitle => &self.formats.card_title,
            TextStyleId::CardMeta => &self.formats.card_meta,
            TextStyleId::ListTitle => &self.formats.list_title,
            TextStyleId::ListMeta => &self.formats.list_meta,
            TextStyleId::PreviewTitle => &self.formats.preview_title,
            TextStyleId::HeroTitle => &self.formats.hero_title,
            TextStyleId::FloatTitle => &self.formats.float_title,
            TextStyleId::FocusLabel => &self.formats.focus_label,
        }
    }

    pub fn draw_text_optical_halo(
        &self,
        style: TextStyleId,
        text: &str,
        rect: D2D_RECT_F,
        color: Rgba,
        halo: Rgba,
    ) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        let w = (rect.right - rect.left).max(1.0);
        let h = (rect.bottom - rect.top).max(1.0);
        let key = hash_text_key(style as u8, w.round() as u32, h.round() as u32, text);

        let layout = {
            let mut cache = self.text_cache.borrow_mut();
            if cache.len() > 1024 {
                cache.clear();
            }
            if let Some(existing) = cache.get(&key) {
                existing.clone()
            } else {
                let format = self.format_for_style(style);
                let wide: Vec<u16> = text.encode_utf16().collect();
                let created = unsafe {
                    self.dwrite_factory
                        .CreateTextLayout(&wide, format, w, h)
                        .ok()
                };
                let Some(l) = created else {
                    return;
                };
                unsafe {
                    if let Ok(ellipsis) = self.dwrite_factory.CreateEllipsisTrimmingSign(format) {
                        let trim = DWRITE_TRIMMING {
                            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                            delimiter: 0,
                            delimiterCount: 0,
                        };
                        let _ = l.SetTrimming(&trim, &ellipsis);
                    }
                }
                cache.insert(key, l.clone());
                l
            }
        };

        unsafe {
            if halo.a > 0.01 {
                if let Some(brush) = self.brush_with(halo) {
                    gpu.ctx.DrawTextLayout(
                        D2D_POINT_2F {
                            x: rect.left,
                            y: rect.top + 1.25,
                        },
                        &layout,
                        brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
            if let Some(brush) = self.brush_with(color) {
                gpu.ctx.DrawTextLayout(
                    D2D_POINT_2F {
                        x: rect.left,
                        y: rect.top,
                    },
                    &layout,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }
    }

    pub fn draw_text_shadowed_cached(
        &self,
        style: TextStyleId,
        text: &str,
        rect: D2D_RECT_F,
        color: Rgba,
        shadow: Option<Rgba>,
    ) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        let w = (rect.right - rect.left).max(1.0);
        let h = (rect.bottom - rect.top).max(1.0);
        let key = hash_text_key(style as u8, w.round() as u32, h.round() as u32, text);

        let layout = {
            let mut cache = self.text_cache.borrow_mut();
            if cache.len() > 1024 {
                cache.clear();
            }
            if let Some(existing) = cache.get(&key) {
                existing.clone()
            } else {
                let format = self.format_for_style(style);
                let wide: Vec<u16> = text.encode_utf16().collect();
                let created = unsafe {
                    self.dwrite_factory
                        .CreateTextLayout(&wide, format, w, h)
                        .ok()
                };
                let Some(l) = created else {
                    return;
                };
                unsafe {
                    if let Ok(ellipsis) = self.dwrite_factory.CreateEllipsisTrimmingSign(format) {
                        let trim = DWRITE_TRIMMING {
                            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                            delimiter: 0,
                            delimiterCount: 0,
                        };
                        let _ = l.SetTrimming(&trim, &ellipsis);
                    }
                }
                cache.insert(key, l.clone());
                l
            }
        };

        unsafe {
            if let Some(sh) = shadow {
                if let Some(brush) = self.brush_with(sh) {
                    gpu.ctx.DrawTextLayout(
                        D2D_POINT_2F {
                            x: rect.left,
                            y: rect.top + 1.15,
                        },
                        &layout,
                        brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
            if let Some(brush) = self.brush_with(color) {
                gpu.ctx.DrawTextLayout(
                    D2D_POINT_2F {
                        x: rect.left,
                        y: rect.top,
                    },
                    &layout,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }
    }

    pub fn text_overflows_box(&self, style: TextStyleId, text: &str, w: f32, h: f32) -> bool {
        if style == TextStyleId::ListTitle {
            return self.measure_text_width(10, text, &self.formats.list_title) > w + 0.5;
        }
        let key = hash_text_key(style as u8, w.round() as u32, h.round() as u32, text);
        if let Some(&cached) = self.overflow_cache.borrow().get(&key) {
            return cached;
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        let format = self.format_for_style(style);
        let res = unsafe {
            if let Ok(layout) = self
                .dwrite_factory
                .CreateTextLayout(&wide, format, w.max(1.0), 1000.0)
            {
                let mut metrics = Default::default();
                if layout.GetMetrics(&mut metrics).is_ok() {
                    metrics.height > h + 0.5
                        || metrics.widthIncludingTrailingWhitespace > w + 0.5
                } else {
                    false
                }
            } else {
                false
            }
        };
        let mut cache = self.overflow_cache.borrow_mut();
        if cache.len() > 512 {
            cache.clear();
        }
        cache.insert(key, res);
        res
    }

    pub fn measure_text_width(&self, cache_tag: u8, text: &str, format: &IDWriteTextFormat) -> f32 {
        let key = hash_text_key(cache_tag, 0, 0, text);
        {
            let cache = self.width_cache.borrow();
            if let Some(&w) = cache.get(&key) {
                return w;
            }
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        let w = unsafe {
            if let Ok(layout) = self.dwrite_factory.CreateTextLayout(&wide, format, 10000.0, 40.0) {
                let mut metrics = Default::default();
                if layout.GetMetrics(&mut metrics).is_ok() {
                    metrics.widthIncludingTrailingWhitespace
                } else {
                    text.len() as f32 * 8.0
                }
            } else {
                text.len() as f32 * 8.0
            }
        };
        let mut cache = self.width_cache.borrow_mut();
        if cache.len() > 512 {
            cache.clear();
        }
        cache.insert(key, w);
        w
    }
}

#[inline]
fn rgba_key(c: Rgba) -> u32 {
    let r = (c.r.clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = (c.g.clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = (c.b.clamp(0.0, 1.0) * 255.0).round() as u32;
    let a = (c.a.clamp(0.0, 1.0) * 255.0).round() as u32;
    (r << 24) | (g << 16) | (b << 8) | a
}

#[inline]
fn hash_text_key(style: u8, w: u32, h: u32, text: &str) -> u64 {
    let mut h_val = 0xcbf2_9ce4_8422_2325u64;
    for b in [style]
        .into_iter()
        .chain(w.to_le_bytes())
        .chain(h.to_le_bytes())
        .chain(text.as_bytes().iter().copied())
    {
        h_val ^= b as u64;
        h_val = h_val.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h_val
}

unsafe fn build_radial_bitmap(
    ctx: &ID2D1DeviceContext,
    size: u32,
    center: Rgba,
) -> Option<ID2D1Bitmap1> {
    let mut bgra = vec![0u8; (size * size * 4) as usize];
    let half = (size as f32 - 1.0) * 0.5;
    for y in 0..size {
        for x in 0..size {
            let nx = (x as f32 - half) / half.max(1.0);
            let ny = (y as f32 - half) / half.max(1.0);
            let dist = (nx * nx + ny * ny).sqrt().min(1.0);
            let falloff = if dist < 0.55 {
                let t = dist / 0.55;
                1.0 - t * t * (3.0 - 2.0 * t) * 0.65
            } else {
                let t = (dist - 0.55) / 0.45;
                0.35 * (1.0 - t * t * (3.0 - 2.0 * t))
            };
            let a = (center.a * falloff).clamp(0.0, 1.0);
            let idx = ((y * size + x) * 4) as usize;
            bgra[idx] = (center.b * a * 255.0).round() as u8;
            bgra[idx + 1] = (center.g * a * 255.0).round() as u8;
            bgra[idx + 2] = (center.r * a * 255.0).round() as u8;
            bgra[idx + 3] = (a * 255.0).round() as u8;
        }
    }
    create_d2d_bitmap(ctx, size, size, &bgra)
}

unsafe fn build_rule_bitmap(
    ctx: &ID2D1DeviceContext,
    edge: Rgba,
    center: Rgba,
) -> Option<ID2D1Bitmap1> {
    let w = 256u32;
    let h = 2u32;
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    for x in 0..w {
        let t = x as f32 / (w - 1) as f32;
        let sym = (1.0 - (t - 0.5).abs() * 2.0).clamp(0.0, 1.0);
        let c = if sym < 0.28 {
            let k = sym / 0.28;
            edge.with_alpha(edge.a * k)
        } else {
            let k = (sym - 0.28) / 0.72;
            Rgba::new(
                edge.r + (center.r - edge.r) * k,
                edge.g + (center.g - edge.g) * k,
                edge.b + (center.b - edge.b) * k,
                edge.a + (center.a - edge.a) * k,
            )
        };
        let r = (c.r * c.a * 255.0).round() as u8;
        let g = (c.g * c.a * 255.0).round() as u8;
        let b = (c.b * c.a * 255.0).round() as u8;
        let a = (c.a * 255.0).round() as u8;
        for row in 0..h {
            let idx = ((row * w + x) * 4) as usize;
            bgra[idx] = b;
            bgra[idx + 1] = g;
            bgra[idx + 2] = r;
            bgra[idx + 3] = a;
        }
    }
    create_d2d_bitmap(ctx, w, h, &bgra)
}

unsafe fn bind_swapchain_bitmap(gpu: &mut GpuTarget, dpi: f32) -> bool {
    let Ok(surface) = gpu.swap_chain.GetBuffer::<IDXGISurface>(0) else {
        return false;
    };
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: dpi,
        dpiY: dpi,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        colorContext: ManuallyDrop::new(None),
    };
    let Ok(bmp) = gpu.ctx.CreateBitmapFromDxgiSurface(&surface, Some(&props)) else {
        return false;
    };
    gpu.ctx.SetTarget(&bmp);
    gpu.ctx.SetDpi(dpi, dpi);
    gpu.target_bitmap = Some(bmp);
    true
}

unsafe fn create_d2d_bitmap(
    ctx: &ID2D1DeviceContext,
    width: u32,
    height: u32,
    bgra: &[u8],
) -> Option<ID2D1Bitmap1> {
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: Default::default(),
        colorContext: ManuallyDrop::new(None),
    };
    let pitch = width * 4;
    ctx.CreateBitmap(
        D2D_SIZE_U { width, height },
        Some(bgra.as_ptr() as _),
        pitch,
        &props,
    )
    .ok()
}

unsafe fn create_formats(factory: &IDWriteFactory) -> Result<TextFormats, String> {
    let font_main = w!("Microsoft YaHei UI");
    let locale = w!("zh-CN");

    let make = |size: f32,
                weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
                align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
                valign: windows::Win32::Graphics::DirectWrite::DWRITE_PARAGRAPH_ALIGNMENT,
                wrap: windows::Win32::Graphics::DirectWrite::DWRITE_WORD_WRAPPING|
     -> Result<IDWriteTextFormat, String> {
        let fmt = factory
            .CreateTextFormat(
                PCWSTR(font_main.as_ptr()),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                PCWSTR(locale.as_ptr()),
            )
            .map_err(|e| format!("CreateTextFormat failed: {e}"))?;
        let _ = fmt.SetTextAlignment(align);
        let _ = fmt.SetParagraphAlignment(valign);
        let _ = fmt.SetWordWrapping(wrap);
        Ok(fmt)
    };

    Ok(TextFormats {
        search: make(
            16.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?,
        chip: make(
            16.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?,
        section: make(
            13.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?,
        card_title: make(
            12.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            DWRITE_WORD_WRAPPING_EMERGENCY_BREAK,
        )?,
        card_meta: make(
            11.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?,
        list_title: make(
            13.2,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?,
        list_sub: make(
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?,
        list_meta: make(
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?,
        badge: make(
            10.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?,
        float_sub: make(
            10.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?,
        preview_title: make(
            16.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            DWRITE_WORD_WRAPPING_WRAP,
        )?,
        preview_body: make(
            12.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            DWRITE_WORD_WRAPPING_WRAP,
        )?,
        hero_title: make(
            15.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            DWRITE_WORD_WRAPPING_EMERGENCY_BREAK,
        )?,
        hero_title_left: make(
            15.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?,
        float_title: make(
            12.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            DWRITE_WORD_WRAPPING_EMERGENCY_BREAK,
        )?,
        focus_label: make(
            15.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            DWRITE_WORD_WRAPPING_EMERGENCY_BREAK,
        )?,
        status: make(
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?,
    })
}
