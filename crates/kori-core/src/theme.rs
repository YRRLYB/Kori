use crate::model::ItemCategory;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn from_hex(hex: u32) -> Self {
        Self::from_hex_alpha(hex, 1.0)
    }

    pub const fn from_hex_alpha(hex: u32, a: f32) -> Self {
        let r = ((hex >> 16) & 0xFF) as f32 / 255.0;
        let g = ((hex >> 8) & 0xFF) as f32 / 255.0;
        let b = (hex & 0xFF) as f32 / 255.0;
        Self { r, g, b, a }
    }

    pub const fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }

    pub fn mix(self, other: Self, t: f32) -> Self {
        let k = t.clamp(0.0, 1.0);
        Self {
            r: self.r + (other.r - self.r) * k,
            g: self.g + (other.g - self.g) * k,
            b: self.b + (other.b - self.b) * k,
            a: self.a + (other.a - self.a) * k,
        }
    }
}

/// Direct-on-Wallpaper Ice Theme: adapts ink polarity, optical text shadow, and
/// gliding halo accents directly to the user's real live wallpaper without any
/// blurred backdrop blanket.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub is_dark: bool,
    pub pill_surface: Rgba,
    pub pill_hover: Rgba,
    pub pill_active: Rgba,
    pub pill_border: Rgba,
    pub pill_rim: Rgba,
    pub halo_fill: Rgba,
    pub halo_border: Rgba,
    pub halo_rim: Rgba,
    pub tile_selected: Rgba,
    pub tile_selected_border: Rgba,
    pub search_results_surface: Rgba,
    pub preview_surface: Rgba,
    pub column_surface: Rgba,
    pub column_header_bg: Rgba,
    pub tag_bg: Rgba,
    pub tag_fg: Rgba,
    pub shadow: Rgba,
    pub text_shadow: Rgba,
    pub accent: Rgba,
    pub accent_soft: Rgba,
    pub mint: Rgba,
    pub ink_primary: Rgba,
    pub ink_secondary: Rgba,
    pub ink_muted: Rgba,
    pub divider: Rgba,
    pub scrollbar_thumb: Rgba,
    pub veil_rgb: [f32; 3],
    pub halo_shadow: Rgba,
    pub rule_edge: Rgba,
    pub rule_center: Rgba,
    pub bloom_color: Rgba,
    pub float_frame_bg: Rgba,
    pub float_frame_border: Rgba,
    pub haze_bg: Rgba,
}

impl Theme {
    pub fn from_wallpaper(is_dark: bool, accent_rgb: [f32; 3], ambient_rgb: [f32; 3]) -> Self {
        let wall_accent = Rgba::new(accent_rgb[0], accent_rgb[1], accent_rgb[2], 1.0);
        let wall_ambient = Rgba::new(ambient_rgb[0], ambient_rgb[1], ambient_rgb[2], 1.0);

        if is_dark {
            let accent = wall_accent.mix(Rgba::from_hex(0x8CCBE6), 0.58);
            let base = wall_ambient.mix(Rgba::from_hex(0x0E1A23), 0.78);
            Self {
                is_dark: true,
                pill_surface: base.with_alpha(0.86),
                pill_hover: base.mix(Rgba::from_hex(0x2D4559), 0.55).with_alpha(0.90),
                pill_active: base.mix(accent, 0.24).with_alpha(0.94),
                pill_border: Rgba::from_hex_alpha(0xD6EAF6, 0.20),
                pill_rim: Rgba::from_hex_alpha(0xEAF6FD, 0.26),
                halo_fill: Rgba::from_hex_alpha(0x264257, 0.78),
                halo_border: Rgba::from_hex_alpha(0x8CD0F5, 0.38),
                halo_rim: Rgba::from_hex_alpha(0xFFFFFF, 0.28),
                tile_selected: accent.with_alpha(0.18),
                tile_selected_border: accent.with_alpha(0.54),
                search_results_surface: base.with_alpha(0.88),
                preview_surface: Rgba::new(15.0 / 255.0, 26.0 / 255.0, 36.0 / 255.0, 0.94),
                column_surface: base.mix(Rgba::from_hex(0x0E1A23), 0.78).with_alpha(0.88),
                column_header_bg: Rgba::from_hex_alpha(0xD8EEFC, 0.05),
                tag_bg: Rgba::from_hex_alpha(0xCCE5F5, 0.12),
                tag_fg: Rgba::from_hex_alpha(0xB8D0E0, 0.92),
                shadow: Rgba::from_hex_alpha(0x040C14, 0.40),
                text_shadow: Rgba::from_hex_alpha(0x03090E, 0.76),
                accent,
                accent_soft: accent.with_alpha(0.22),
                mint: Rgba::from_hex(0x52D6CC),
                ink_primary: Rgba::from_hex_alpha(0xEEF5F9, 0.98),
                ink_secondary: Rgba::from_hex_alpha(0xC6D6E2, 0.92),
                ink_muted: Rgba::from_hex_alpha(0x96AABA, 0.84),
                divider: Rgba::from_hex_alpha(0xD6EAF6, 0.24),
                scrollbar_thumb: Rgba::from_hex_alpha(0xD2E7F7, 0.38),
                veil_rgb: [0.031, 0.067, 0.094],
                halo_shadow: Rgba::from_hex_alpha(0x03090E, 0.88),
                rule_edge: Rgba::from_hex_alpha(0x56BAE8, 0.78),
                rule_center: Rgba::from_hex_alpha(0xBEECFF, 0.95),
                bloom_color: Rgba::new(0.85, 0.93, 1.0, 0.18),
                float_frame_bg: Rgba::from_hex_alpha(0xE2F1FA, 0.085),
                float_frame_border: Rgba::from_hex_alpha(0xE2F1FA, 0.16),
                haze_bg: Rgba::new(0.04, 0.07, 0.10, 0.10),
            }
        } else {
            let accent = wall_accent.mix(Rgba::from_hex(0x1F6E97), 0.62);
            let base = wall_ambient.mix(Rgba::from_hex(0xF6FAFD), 0.72);
            Self {
                is_dark: false,
                pill_surface: base.with_alpha(0.90),
                pill_hover: base.mix(Rgba::from_hex(0xFFFFFF), 0.65).with_alpha(0.94),
                pill_active: Rgba::from_hex_alpha(0xFFFFFF, 0.96),
                pill_border: Rgba::from_hex_alpha(0x10202B, 0.14),
                pill_rim: Rgba::from_hex_alpha(0xFFFFFF, 0.88),
                halo_fill: Rgba::from_hex_alpha(0xE3F1FA, 0.86),
                halo_border: Rgba::from_hex_alpha(0x5D9AC2, 0.44),
                halo_rim: Rgba::from_hex_alpha(0xFFFFFF, 0.88),
                tile_selected: accent.with_alpha(0.14),
                tile_selected_border: accent.with_alpha(0.48),
                search_results_surface: base.with_alpha(0.92),
                preview_surface: Rgba::new(246.0 / 255.0, 250.0 / 255.0, 252.0 / 255.0, 0.96),
                column_surface: base.mix(Rgba::from_hex(0xF6FAFD), 0.72).with_alpha(0.90),
                column_header_bg: Rgba::from_hex_alpha(0x1B6D9C, 0.04),
                tag_bg: Rgba::from_hex_alpha(0x1B6D9C, 0.09),
                tag_fg: Rgba::from_hex_alpha(0x32526B, 0.92),
                shadow: Rgba::from_hex_alpha(0x0E2234, 0.16),
                text_shadow: Rgba::from_hex_alpha(0xFFFFFF, 0.78),
                accent,
                accent_soft: accent.with_alpha(0.16),
                mint: Rgba::from_hex(0x177C76),
                ink_primary: Rgba::from_hex_alpha(0x10202B, 0.97),
                ink_secondary: Rgba::from_hex_alpha(0x344A5B, 0.94),
                ink_muted: Rgba::from_hex_alpha(0x607889, 0.88),
                divider: Rgba::from_hex_alpha(0x10202B, 0.20),
                scrollbar_thumb: Rgba::from_hex_alpha(0x2E506B, 0.34),
                veil_rgb: [0.957, 0.973, 0.984],
                halo_shadow: Rgba::from_hex_alpha(0xFFFFFF, 0.92),
                rule_edge: Rgba::from_hex_alpha(0x127AB2, 0.62),
                rule_center: Rgba::from_hex_alpha(0x0A6CA8, 0.90),
                bloom_color: Rgba::new(1.0, 1.0, 1.0, 0.22),
                float_frame_bg: Rgba::from_hex_alpha(0xFFFFFF, 0.36),
                float_frame_border: Rgba::from_hex_alpha(0x10202B, 0.12),
                haze_bg: Rgba::new(1.0, 1.0, 1.0, 0.06),
            }
        }
    }

    pub fn glacial_light() -> Self {
        Self::from_wallpaper(false, [0.12, 0.43, 0.61], [0.90, 0.94, 0.97])
    }

    pub fn nordic_dark() -> Self {
        Self::from_wallpaper(true, [0.40, 0.71, 0.87], [0.09, 0.14, 0.19])
    }

    pub const fn badge_colors(self, category: ItemCategory) -> (Rgba, Rgba) {
        if self.is_dark {
            match category {
                ItemCategory::App => (Rgba::from_hex(0x1D3B4F), Rgba::from_hex(0x74C0E8)),
                ItemCategory::Document => (Rgba::from_hex(0x1F3A47), Rgba::from_hex(0x88B8D4)),
                ItemCategory::Image => (Rgba::from_hex(0x1A3D3D), Rgba::from_hex(0x5CD6CD)),
                ItemCategory::Archive => (Rgba::from_hex(0x293545), Rgba::from_hex(0x9CB2CE)),
                ItemCategory::Folder => (Rgba::from_hex(0x1E3645), Rgba::from_hex(0x7AB5D6)),
                _ => (Rgba::from_hex(0x24323F), Rgba::from_hex(0x95AAB9)),
            }
        } else {
            match category {
                ItemCategory::App => (Rgba::from_hex(0xD8ECF7), Rgba::from_hex(0x185F8A)),
                ItemCategory::Document => (Rgba::from_hex(0xDFECF4), Rgba::from_hex(0x2B5E7D)),
                ItemCategory::Image => (Rgba::from_hex(0xD6EFEC), Rgba::from_hex(0x176E68)),
                ItemCategory::Archive => (Rgba::from_hex(0xE1E8F0), Rgba::from_hex(0x455C73)),
                ItemCategory::Folder => (Rgba::from_hex(0xDBEAF4), Rgba::from_hex(0x236287)),
                _ => (Rgba::from_hex(0xE4ECF2), Rgba::from_hex(0x526A7C)),
            }
        }
    }
}

#[inline]
fn srgb_luma(c: [f32; 3]) -> f32 {
    let lin = |v: f32| {
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

#[inline]
fn wcag_ratio(a: [f32; 3], b: [f32; 3]) -> f32 {
    let l1 = srgb_luma(a);
    let l2 = srgb_luma(b);
    let hi = l1.max(l2);
    let lo = l1.min(l2);
    (hi + 0.05) / (lo + 0.05)
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn local_contrast(cols: usize, rows: usize, luma: &[f32], cx: usize, cy: usize) -> f32 {
    let mut sum = 0.0f32;
    let mut sum2 = 0.0f32;
    let mut n = 0usize;
    for j in -1isize..=1 {
        for i in -1isize..=1 {
            let x = cx as isize + i;
            let y = cy as isize + j;
            if x < 0 || y < 0 || x >= cols as isize || y >= rows as isize {
                continue;
            }
            let l = luma[y as usize * cols + x as usize];
            sum += l;
            sum2 += l * l;
            n += 1;
        }
    }
    let m = sum / n.max(1) as f32;
    (sum2 / n.max(1) as f32 - m * m).max(0.0).sqrt()
}

/// Computes a 96x54 premultiplied BGRA optical frost veil directly from the wallpaper
/// grid, feathering 150px around protected zones and boosting locally where WCAG
/// contrast between text ink and background falls below 4.6:1.
pub fn build_veil_bgra(
    cols: u32,
    rows: u32,
    rgb: &[[f32; 3]],
    luma: &[f32],
    protect_rects: &[(f32, f32, f32, f32)],
    text_rects: &[(f32, f32, f32, f32)],
    theme: Theme,
    screen_w: f32,
    screen_h: f32,
) -> Vec<u8> {
    let cols_u = cols as usize;
    let rows_u = rows as usize;
    if cols_u == 0 || rows_u == 0 || rgb.len() < cols_u * rows_u || luma.len() < cols_u * rows_u {
        return Vec::new();
    }

    let cw = screen_w.max(1.0) / cols_u as f32;
    let ch = screen_h.max(1.0) / rows_u as f32;
    let feather = 150.0f32;
    let ink = [theme.ink_primary.r, theme.ink_primary.g, theme.ink_primary.b];

    let mut alpha = vec![0.0f32; cols_u * rows_u];
    let mut boost = 1.0f32;

    for pass in 0..4 {
        for cy in 0..rows_u {
            for cx in 0..cols_u {
                let k = cy * cols_u + cx;
                let l = luma[k];
                let c = (local_contrast(cols_u, rows_u, luma, cx, cy) * 2.4).min(1.0);
                let base = if theme.is_dark {
                    0.10 + 0.40 * c + 0.30 * ((l - 0.40) / 0.45).clamp(0.0, 1.0)
                } else {
                    0.12 + 0.38 * c + 0.34 * ((0.60 - l) / 0.45).clamp(0.0, 1.0)
                };
                let px = (cx as f32 + 0.5) * cw;
                let py = (cy as f32 + 0.5) * ch;
                let mut dmin = 1e9f32;
                for &(rx, ry, rw, rh) in protect_rects {
                    let dx = (rx - px).max(0.0).max(px - (rx + rw));
                    let dy = (ry - py).max(0.0).max(py - (ry + rh));
                    dmin = dmin.min(dx.hypot(dy));
                }
                alpha[k] = (base * boost * (1.0 - smoothstep(0.0, feather, dmin))).clamp(0.0, 0.66);
            }
        }

        if pass == 3 || text_rects.is_empty() {
            break;
        }
        let mut min_cr = 99.0f32;
        for &(rx, ry, rw, rh) in text_rects {
            let x0 = (rx / cw).floor().clamp(0.0, (cols_u - 1) as f32) as usize;
            let x1 = ((rx + rw) / cw).floor().clamp(0.0, (cols_u - 1) as f32) as usize;
            let y0 = (ry / ch).floor().clamp(0.0, (rows_u - 1) as f32) as usize;
            let y1 = ((ry + rh) / ch).floor().clamp(0.0, (rows_u - 1) as f32) as usize;
            for cy in y0..=y1 {
                for cx in x0..=x1 {
                    let k = cy * cols_u + cx;
                    let a = alpha[k];
                    let cell = rgb[k];
                    let bg = [
                        cell[0] * (1.0 - a) + theme.veil_rgb[0] * a,
                        cell[1] * (1.0 - a) + theme.veil_rgb[1] * a,
                        cell[2] * (1.0 - a) + theme.veil_rgb[2] * a,
                    ];
                    min_cr = min_cr.min(wcag_ratio(ink, bg));
                }
            }
        }
        if min_cr >= 4.6 {
            break;
        }
        boost *= 1.22;
    }

    let mut out = vec![0u8; cols_u * rows_u * 4];
    for (i, &a) in alpha.iter().enumerate() {
        let off = i * 4;
        out[off] = (theme.veil_rgb[2] * a * 255.0).round().clamp(0.0, 255.0) as u8;
        out[off + 1] = (theme.veil_rgb[1] * a * 255.0).round().clamp(0.0, 255.0) as u8;
        out[off + 2] = (theme.veil_rgb[0] * a * 255.0).round().clamp(0.0, 255.0) as u8;
        out[off + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    out
}
