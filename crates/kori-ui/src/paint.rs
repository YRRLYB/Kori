use crate::d2d::{d2d_color, rect_f, round_rect_f, D2dContext, TextStyleId};
use crate::layout::{
    display_item_name, FloatFilter, FloatItemLayout, HitTarget, PreviewSheetLayout, RectF, UiLayout,
};
use kori_core::{format_size, DesktopItem, Rgba, Theme, ThemeMode};
use std::collections::HashSet;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ELLIPSE,
    D2D1_INTERPOLATION_MODE_LINEAR,
};

#[derive(Debug, Clone, Copy)]
pub struct AnimatedItemPose {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub alpha: f32,
}

#[derive(Debug, Clone)]
pub struct ExitingItemPose {
    pub item: DesktopItem,
    pub is_hero: bool,
    pub x: f32,
    pub y: f32,
    pub icon_w: f32,
    pub label_w: f32,
    pub label_h: f32,
    pub scale: f32,
    pub alpha: f32,
}

#[derive(Debug, Clone)]
pub struct DragOverlayState {
    pub item_key: String,
    pub item: DesktopItem,
    pub is_hero: bool,
    pub cursor_x: f32,
    pub cursor_y: f32,
    pub icon_size: f32,
    pub drop_slot_rect: Option<RectF>,
}

pub struct PaintModel<'a> {
    pub theme: Theme,
    pub theme_mode: ThemeMode,
    pub layout: &'a UiLayout,
    pub active_filter: FloatFilter,
    pub desktop_count: usize,
    pub pc_indexed_count: usize,
    pub pc_scan_done: bool,
    pub query: &'a str,
    pub search_focused: bool,
    pub caret_visible: bool,
    pub select_all: bool,
    pub search_elapsed_us: u64,
    pub search_pruned_pct: u8,
    pub hover: HitTarget,
    pub pressed: HitTarget,
    pub press_scale: f32,
    pub hovered_lift: f32,
    pub prev_hovered: Option<usize>,
    pub prev_hovered_lift: f32,
    pub selected_item: Option<usize>,
    pub clean_desktop: bool,
    pub desktop_visible_set: &'a HashSet<String>,
    pub now_unix: u64,
    pub preview_item: Option<&'a DesktopItem>,
    pub preview_text: Option<&'a str>,
    pub entrance_raw: f32,
    pub animating_out: bool,
    pub summon_origin: (f32, f32),
    pub block_offset: (f32, f32),
    pub bloom_pos: (f32, f32),
    pub bloom_alpha: f32,
    pub item_poses: &'a [AnimatedItemPose],
    pub exiting_items: &'a [ExitingItemPose],
    pub chip_indicator: (f32, f32),
    pub focus_label_pose: (f32, f32, f32),
    pub drag_state: Option<&'a DragOverlayState>,
    pub toast: Option<(&'a str, f32)>,
}

pub fn render_frame(d2d: &D2dContext, model: &PaintModel<'_>) {
    let Some(gpu) = d2d.gpu.as_ref() else {
        return;
    };
    let ctx = &gpu.ctx;
    let layout = model.layout;
    let alpha = model.entrance_raw.clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - alpha).powi(3);

    unsafe {
        ctx.BeginDraw();
        ctx.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        ctx.SetTransform(&identity_matrix());
        // Transparent background so the real Windows wallpaper shines through unobstructed
        ctx.Clear(Some(&d2d_color(Rgba::new(0.0, 0.0, 0.0, 0.0))));

        // 1. Optical WCAG Frost Veil behind text zones (96x54 bitmap stretched linearly)
        if let Some(veil_bmp) = &d2d.veil_bitmap {
            if ease > 0.01 {
                let dest = rect_f(0.0, 0.0, layout.width, layout.height);
                ctx.DrawBitmap(
                    veil_bmp,
                    Some(&dest),
                    ease,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    None,
                    None,
                );
            }
        }

        // 2. Feathered soft ambient haze behind the constellation (cached GPU bitmap)
        if ease > 0.01 {
            let hr = layout.haze_rect;
            d2d.draw_tinted_glow(
                d2d.haze_bitmap.as_ref(),
                hr.x + hr.w * 0.5,
                hr.y + hr.h * 0.5,
                hr.w * 0.62,
                hr.h * 0.62,
                ease,
            );
        }

        // 3. Cursor cold-light bloom (#bloom, cached GPU bitmap)
        if model.bloom_alpha > 0.01 && ease > 0.05 {
            d2d.draw_tinted_glow(
                d2d.bloom_bitmap.as_ref(),
                model.bloom_pos.0,
                model.bloom_pos.1,
                420.0 * layout.scale,
                420.0 * layout.scale,
                model.bloom_alpha * ease,
            );
        }

        // 4. Floating constellation with subtle parallax drift
        let parallax_xy = (model.block_offset.0 * ease, model.block_offset.1 * ease);
        let parallax = Matrix3x2 {
            M11: 1.0,
            M12: 0.0,
            M21: 0.0,
            M22: 1.0,
            M31: parallax_xy.0,
            M32: parallax_xy.1,
        };
        ctx.SetTransform(&parallax);

        paint_search_band(d2d, ctx, model, alpha);

        if let Some(rule) = layout.hero_rule {
            d2d.draw_cached_glow_rule(rect_f(rule.x, rule.y, rule.w, rule.h), ease);
        }

        // Subtle cluster headers (工具 / 游戏 / 文件 / 全电脑)
        if ease > 0.02 {
            for hdr in &layout.cluster_headers {
                let hr = hdr.rect;
                if let Some(b) = d2d.brush_with(model.theme.accent.with_alpha(0.75 * ease)) {
                    ctx.FillRoundedRectangle(
                        &round_rect_f(hr.x, hr.y + (hr.h - 10.0) * 0.5, 3.0, 10.0, 1.5),
                        b,
                    );
                }
                d2d.draw_text_shadowed(
                    &hdr.title,
                    &d2d.formats.section,
                    rect_f(hr.x + 9.0, hr.y - 1.0, (hr.w - 9.0).max(60.0), hr.h + 2.0),
                    model.theme.ink_secondary.with_alpha(model.theme.ink_secondary.a * ease),
                    model.theme.halo_shadow.with_alpha(model.theme.halo_shadow.a * ease),
                );
            }
        }

        for ex in model.exiting_items {
            paint_exiting_item(d2d, ctx, ex, model, parallax_xy, ease);
        }

        for it in &layout.items {
            paint_float_item(d2d, ctx, it, model, parallax_xy, alpha);
        }

        // Critical: restore parallax transform so focus label & drag overlay don't inherit the last item's scale/translation
        ctx.SetTransform(&parallax);

        paint_focus_label(d2d, ctx, model, ease);
        if let Some(ds) = model.drag_state {
            paint_drag_overlay(d2d, ctx, ds, model, parallax_xy);
        }

        ctx.SetTransform(&identity_matrix());

        if let Some(sheet) = &layout.preview_sheet {
            paint_preview_sheet(d2d, ctx, model, sheet, alpha);
        }

        if let Some((text, toast_alpha)) = model.toast {
            paint_toast_pill(d2d, ctx, model, text, toast_alpha * ease);
        }

        let _ = ctx.EndDraw(None, None);
    }

    d2d.present();
}

fn identity_matrix() -> Matrix3x2 {
    Matrix3x2 {
        M11: 1.0,
        M12: 0.0,
        M21: 0.0,
        M22: 1.0,
        M31: 0.0,
        M32: 0.0,
    }
}

fn ripple_progress(it: &FloatItemLayout, model: &PaintModel<'_>) -> (f32, f32, f32) {
    let raw = model.entrance_raw.clamp(0.0, 1.0);
    if model.animating_out {
        let ease = 1.0 - (1.0 - raw).powi(3);
        return (ease, 1.0, (1.0 - ease) * 14.0);
    }
    if raw >= 0.998 {
        return (1.0, 1.0, 0.0);
    }
    let dist = (it.cx - model.summon_origin.0).hypot(it.cy - model.summon_origin.1);
    let delay = (0.02 + dist / 4200.0).min(0.45);
    let t = ((raw - delay) / (1.0 - delay).max(0.1)).clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - t).powi(3);
    (ease, 1.18 - 0.18 * ease, (1.0 - ease) * -22.0)
}

unsafe fn paint_search_band(
    d2d: &D2dContext,
    ctx: &ID2D1DeviceContext,
    model: &PaintModel<'_>,
    alpha: f32,
) {
    let theme = model.theme;
    let layout = model.layout;
    let ease = 1.0 - (1.0 - alpha).powi(3);
    if ease <= 0.01 {
        return;
    }

    // Frostline floating search capsule (alpha-modulated directly, zero offscreen PushLayer)
    let sb = layout.search_box;
    let enter_dx = (1.0 - ease) * 20.0;
    let sbr = RectF::new(sb.x + enter_dx, sb.y, sb.w, sb.h);
    let rad = sbr.h * 0.5;

    // Two-layer soft floating elevation shadow (ambient diffusion + contact shadow)
    if let Some(b) = d2d.brush_with(theme.shadow.with_alpha(theme.shadow.a * 0.72 * ease)) {
        ctx.FillRoundedRectangle(
            &round_rect_f(sbr.x - 1.0, sbr.y + 7.0, sbr.w + 2.0, sbr.h + 4.0, rad + 2.0),
            b,
        );
    }
    if let Some(b) = d2d.brush_with(theme.shadow.with_alpha(theme.shadow.a * 0.38 * ease)) {
        ctx.FillRoundedRectangle(
            &round_rect_f(sbr.x, sbr.y + 2.5, sbr.w, sbr.h + 1.0, rad),
            b,
        );
    }
    if model.search_focused {
        if let Some(b) = d2d.brush_with(theme.accent.with_alpha(0.14 * ease)) {
            ctx.FillRoundedRectangle(
                &round_rect_f(sbr.x - 2.5, sbr.y - 2.5, sbr.w + 5.0, sbr.h + 5.0, rad + 2.5),
                b,
            );
        }
    }
    if let Some(b) = d2d.brush_with(theme.pill_surface.with_alpha(theme.pill_surface.a * ease)) {
        ctx.FillRoundedRectangle(&round_rect_f(sbr.x, sbr.y, sbr.w, sbr.h, rad), b);
    }
    if let Some(b) = d2d.brush_with(theme.pill_rim.with_alpha(theme.pill_rim.a * 0.68 * ease)) {
        ctx.DrawRoundedRectangle(
            &round_rect_f(
                sbr.x + 1.5,
                sbr.y + 1.5,
                sbr.w - 3.0,
                sbr.h - 3.0,
                (rad - 1.5).max(8.0),
            ),
            b,
            1.0,
            None,
        );
    }
    let border_col = if model.search_focused {
        theme
            .accent
            .mix(theme.pill_rim, 0.35)
            .with_alpha(0.78 * ease)
    } else {
        theme.pill_border.with_alpha(theme.pill_border.a * ease)
    };
    let border_w = if model.search_focused { 1.25 } else { 1.0 };
    if let Some(b) = d2d.brush_with(border_col) {
        ctx.DrawRoundedRectangle(
            &round_rect_f(sbr.x + 0.5, sbr.y + 0.5, sbr.w - 1.0, sbr.h - 1.0, rad),
            b,
            border_w,
            None,
        );
    }

    // Crisp optical magnifying glass
    let lx = sbr.x + 24.0;
    let ly = sbr.y + sbr.h * 0.5 - 1.0;
    if let Some(b) = d2d.brush_with(theme.accent.with_alpha(0.92 * ease)) {
        ctx.DrawEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: lx, y: ly },
                radiusX: 6.2,
                radiusY: 6.2,
            },
            b,
            1.65,
            None,
        );
        ctx.DrawLine(
            D2D_POINT_2F {
                x: lx + 4.4,
                y: ly + 4.4,
            },
            D2D_POINT_2F {
                x: lx + 8.6,
                y: ly + 8.6,
            },
            b,
            1.75,
            None,
        );
    }

    let text_x = sbr.x + 46.0;
    let ready_label = if model.query.is_empty() && model.search_focused && sbr.w >= 340.0 {
        if model.pc_indexed_count >= 10_000 {
            format!("{:.1}万 项", model.pc_indexed_count as f32 / 10_000.0)
        } else if model.pc_indexed_count > 0 {
            format!("{} 项", model.pc_indexed_count)
        } else {
            "就绪".to_string()
        }
    } else {
        String::new()
    };
    let ready_pill_w = if !ready_label.is_empty() {
        (d2d.measure_text_width(12, &ready_label, &d2d.formats.badge) + 24.0).clamp(58.0, 88.0)
    } else {
        0.0
    };
    let perf_label = if !model.query.is_empty() && model.search_elapsed_us > 0 {
        if model.search_elapsed_us >= 1000 {
            format!("{:.1}ms", model.search_elapsed_us as f64 / 1000.0)
        } else {
            format!("{}µs", model.search_elapsed_us)
        }
    } else {
        String::new()
    };
    let perf_pill_w = if !perf_label.is_empty() && sbr.w >= 340.0 {
        (d2d.measure_text_width(11, &perf_label, &d2d.formats.badge) + 14.0).clamp(44.0, 72.0)
    } else {
        0.0
    };
    let right_lim = if model.query.is_empty() {
        sbr.x + sbr.w - 16.0 - if ready_pill_w > 0.0 { ready_pill_w + 8.0 } else { 0.0 }
    } else {
        layout.search_clear_btn.x + enter_dx - 10.0 - if perf_pill_w > 0.0 { perf_pill_w + 8.0 } else { 0.0 }
    };
    let text_w = (right_lim - text_x).max(60.0);
    let text_rect = rect_f(text_x, sbr.y, text_w, sbr.h);

    ctx.PushAxisAlignedClip(&text_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    if model.query.is_empty() {
        if model.search_focused && model.caret_visible {
            if let Some(b) = d2d.brush_with(theme.accent.with_alpha(0.90 * ease)) {
                ctx.DrawLine(
                    D2D_POINT_2F {
                        x: text_x + 1.5,
                        y: sbr.y + 14.0,
                    },
                    D2D_POINT_2F {
                        x: text_x + 1.5,
                        y: sbr.y + sbr.h - 14.0,
                    },
                    b,
                    1.6,
                    None,
                );
            }
        }
        let ph_x = if model.search_focused {
            text_x + 7.0
        } else {
            text_x
        };
        let ph_rect = rect_f(ph_x, sbr.y, (right_lim - ph_x).max(40.0), sbr.h);
        d2d.draw_text_clipped(
            "搜索应用、文件或拼音…",
            &d2d.formats.search,
            ph_rect,
            theme.ink_muted.with_alpha(theme.ink_muted.a * 0.92 * ease),
        );
    } else {
        let cw = d2d.measure_text_width(1, model.query, &d2d.formats.search);
        let scroll_x = (cw - (text_w - 6.0)).max(0.0);
        if model.select_all && cw > 0.5 {
            let sel_w = (cw + 2.0).min(text_w);
            if let Some(b) = d2d.brush_with(theme.accent.with_alpha(0.22 * ease)) {
                ctx.FillRoundedRectangle(
                    &round_rect_f(text_x - 2.0, sbr.y + 11.0, sel_w + 4.0, sbr.h - 22.0, 6.0),
                    b,
                );
            }
        }
        let draw_rect = rect_f(text_x - scroll_x, sbr.y, (cw + 18.0).max(text_w), sbr.h);
        d2d.draw_text_clipped(model.query, &d2d.formats.search, draw_rect, theme.ink_primary);
        if model.search_focused && model.caret_visible {
            let caret_x = (text_x + cw - scroll_x + 2.0).clamp(text_x + 2.0, right_lim - 3.0);
            if let Some(b) = d2d.brush_with(theme.accent.with_alpha(0.95 * ease)) {
                ctx.DrawLine(
                    D2D_POINT_2F {
                        x: caret_x,
                        y: sbr.y + 14.0,
                    },
                    D2D_POINT_2F {
                        x: caret_x,
                        y: sbr.y + sbr.h - 14.0,
                    },
                    b,
                    1.6,
                    None,
                );
            }
        }
    }
    ctx.PopAxisAlignedClip();

    if ready_pill_w > 0.0 {
        let px = sbr.x + sbr.w - ready_pill_w - 13.0;
        let py = sbr.y + (sbr.h - 22.0) * 0.5;
        if let Some(b) = d2d.brush_with(theme.accent_soft.with_alpha(0.55 * ease)) {
            ctx.FillRoundedRectangle(&round_rect_f(px, py, ready_pill_w, 22.0, 11.0), b);
        }
        if let Some(b) = d2d.brush_with(theme.mint.with_alpha(0.92 * ease)) {
            ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: px + 10.0,
                        y: py + 11.0,
                    },
                    radiusX: 2.8,
                    radiusY: 2.8,
                },
                b,
            );
        }
        d2d.draw_text(
            &ready_label,
            &d2d.formats.badge,
            rect_f(px + 13.0, py, ready_pill_w - 16.0, 22.0),
            theme.ink_secondary.with_alpha(0.90 * ease),
        );
    }

    if !model.query.is_empty() {
        let clr = layout.search_clear_btn;
        if perf_pill_w > 0.0 {
            let px = clr.x + enter_dx - perf_pill_w - 8.0;
            let py = sbr.y + (sbr.h - 22.0) * 0.5;
            if let Some(b) = d2d.brush_with(theme.accent_soft.with_alpha(0.55 * ease)) {
                ctx.FillRoundedRectangle(&round_rect_f(px, py, perf_pill_w, 22.0, 11.0), b);
            }
            d2d.draw_text(
                &perf_label,
                &d2d.formats.badge,
                rect_f(px, py, perf_pill_w, 22.0),
                theme.accent.with_alpha(0.92 * ease),
            );
        }
        if let Some(b) = d2d.brush_with(if model.hover == HitTarget::SearchClear {
            theme.tile_selected
        } else {
            theme.float_frame_bg
        }) {
            ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: clr.x + enter_dx + clr.w * 0.5,
                        y: clr.y + clr.h * 0.5,
                    },
                    radiusX: clr.w * 0.5,
                    radiusY: clr.h * 0.5,
                },
                b,
            );
        }
        d2d.draw_text(
            "×",
            &d2d.formats.chip,
            rect_f(clr.x + enter_dx, clr.y - 1.0, clr.w, clr.h),
            theme.ink_secondary,
        );
    }

    // Minimal filter chips (全部 / 应用 / 游戏 / 文件 / 最近) with gliding indicator
    for (idx, chip) in layout.chips.iter().enumerate() {
        let is_active = chip.filter == model.active_filter;
        let is_hov = model.hover == HitTarget::Chip(idx);
        let fg = if is_active || is_hov {
            theme.ink_primary
        } else {
            theme.ink_secondary
        };
        d2d.draw_text_shadowed(
            chip.filter.label(),
            &d2d.formats.chip,
            rect_f(chip.rect.x, chip.rect.y, chip.rect.w, chip.rect.h - 3.0),
            fg,
            theme.halo_shadow,
        );
    }
    if let Some(first_chip) = layout.chips.first() {
        let (ind_x, ind_w) = model.chip_indicator;
        if ind_w > 6.0 {
            if let Some(b) = d2d.brush_with(theme.accent) {
                ctx.FillRoundedRectangle(
                    &round_rect_f(
                        ind_x + 4.0,
                        first_chip.rect.y + first_chip.rect.h - 2.5,
                        (ind_w - 8.0).max(16.0),
                        2.5,
                        1.2,
                    ),
                    b,
                );
            }
        }
    }

    // Top-right status line: drag hint OR hovered item info OR clickable controls
    let sr = layout.status_rect;
    if model.drag_state.is_some() {
        d2d.draw_text_shadowed(
            "拖动调整位置 · 松手永久保存 · 按住 Alt 拖出到外部软件",
            &d2d.formats.list_meta,
            rect_f(sr.x - 180.0, sr.y, sr.w + 180.0, sr.h),
            theme.accent,
            theme.text_shadow,
        );
    } else if let HitTarget::Item(idx) = model.hover {
        if let Some(it) = layout.items.get(idx) {
            let pin_tag = if model.desktop_visible_set.contains(&it.item.path_key()) {
                "常驻 · "
            } else {
                ""
            };
            let msg = format!(
                "{} · {}{}",
                it.item.name,
                pin_tag,
                it.item.format_meta(model.now_unix)
            );
            d2d.draw_text_shadowed(
                &msg,
                &d2d.formats.list_meta,
                rect_f(sr.x - 160.0, sr.y, sr.w + 160.0, sr.h),
                theme.ink_secondary,
                theme.text_shadow,
            );
        }
    } else {
        let sc = layout.status_clean_btn;
        let st = layout.status_theme_btn;
        let count_lbl = format!("{} 项  · ", model.desktop_count);
        d2d.draw_text_shadowed(
            &count_lbl,
            &d2d.formats.list_meta,
            rect_f(sc.x - 110.0, sc.y, 108.0, sc.h),
            theme.ink_muted,
            theme.text_shadow,
        );

        let clean_txt = if model.clean_desktop {
            "桌面已净化"
        } else {
            "桌面未净化"
        };
        let clean_hov = model.hover == HitTarget::StatusClean;
        d2d.draw_text_shadowed(
            clean_txt,
            &d2d.formats.status,
            rect_f(sc.x, sc.y, sc.w, sc.h),
            if clean_hov {
                theme.ink_primary
            } else {
                theme.ink_secondary
            },
            theme.text_shadow,
        );
        if let Some(b) = d2d.brush_with(if clean_hov { theme.accent } else { theme.divider }) {
            ctx.DrawLine(
                D2D_POINT_2F {
                    x: sc.x + 6.0,
                    y: sc.y + sc.h - 3.0,
                },
                D2D_POINT_2F {
                    x: sc.x + sc.w - 6.0,
                    y: sc.y + sc.h - 3.0,
                },
                b,
                1.0,
                None,
            );
        }

        let tm = match model.theme_mode {
            ThemeMode::Auto => "自适应",
            ThemeMode::Light => "冰瓷",
            ThemeMode::Dark => "寒夜",
        };
        let theme_txt = format!("主题 {tm}");
        let theme_hov = model.hover == HitTarget::StatusTheme;
        d2d.draw_text_shadowed(
            &theme_txt,
            &d2d.formats.status,
            rect_f(st.x, st.y, st.w, st.h),
            if theme_hov {
                theme.ink_primary
            } else {
                theme.ink_secondary
            },
            theme.text_shadow,
        );
        if let Some(b) = d2d.brush_with(if theme_hov {
            theme.accent.with_alpha(theme.accent.a * ease)
        } else {
            theme.divider.with_alpha(theme.divider.a * ease)
        }) {
            ctx.DrawLine(
                D2D_POINT_2F {
                    x: st.x + 6.0,
                    y: st.y + st.h - 3.0,
                },
                D2D_POINT_2F {
                    x: st.x + st.w - 6.0,
                    y: st.y + st.h - 3.0,
                },
                b,
                1.0,
                None,
            );
        }
    }
}

unsafe fn paint_float_item(
    d2d: &D2dContext,
    ctx: &ID2D1DeviceContext,
    it: &FloatItemLayout,
    model: &PaintModel<'_>,
    parallax_xy: (f32, f32),
    _alpha: f32,
) {
    let (wave_a, wave_s, wave_y) = ripple_progress(it, model);
    if wave_a <= 0.01 {
        return;
    }

    let pose = model.item_poses.get(it.item_index).copied();
    let anim_x = pose.map(|p| p.x).unwrap_or(it.icon_rect.x);
    let anim_y = pose.map(|p| p.y).unwrap_or(it.icon_rect.y);
    let anim_s = pose.map(|p| p.scale).unwrap_or(1.0);
    let anim_a = pose.map(|p| p.alpha).unwrap_or(1.0);
    if anim_a <= 0.01 {
        return;
    }

    let dx = anim_x - it.icon_rect.x;
    let dy = anim_y - it.icon_rect.y;
    let theme = model.theme;

    // If this item is currently being dragged, render a subtle ghost slot in-grid.
    if let Some(ds) = model.drag_state {
        if ds.item_key.eq_ignore_ascii_case(&it.item.id) || ds.item.path == it.item.path {
            let ghost_xform = Matrix3x2 {
                M11: 1.0,
                M12: 0.0,
                M21: 0.0,
                M22: 1.0,
                M31: parallax_xy.0 + dx,
                M32: parallax_xy.1 + dy,
            };
            ctx.SetTransform(&ghost_xform);
            let hr = it.hit_rect;
            if let Some(b) = d2d.brush_with(theme.accent_soft.with_alpha(0.35)) {
                ctx.FillRoundedRectangle(&round_rect_f(hr.x, hr.y, hr.w, hr.h, 8.0), b);
            }
            if let Some(b) = d2d.brush_with(theme.accent.with_alpha(0.65)) {
                ctx.DrawRoundedRectangle(
                    &round_rect_f(hr.x + 0.5, hr.y + 0.5, hr.w - 1.0, hr.h - 1.0, 8.0),
                    b,
                    1.2,
                    None,
                );
            }
            return;
        }
    }

    let is_hov = model.drag_state.is_none() && model.hover == HitTarget::Item(it.item_index);
    let is_prev_hov = model.drag_state.is_none()
        && !is_hov
        && model.prev_hovered == Some(it.item_index)
        && model.prev_hovered_lift > 0.02;
    let is_sel = model.selected_item == Some(it.item_index);
    let is_pressed = model.drag_state.is_none() && model.pressed == HitTarget::Item(it.item_index);

    let lift_amt = if is_hov {
        model.hovered_lift
    } else if is_prev_hov {
        model.prev_hovered_lift
    } else {
        0.0
    };

    let target_alpha = if it.dim && !is_hov {
        0.30 * (1.0 - lift_amt * 0.7) + 1.0 * (lift_amt * 0.7)
    } else {
        1.0
    };
    let final_alpha = wave_a * target_alpha * anim_a;

    let base_scale = if it.dim {
        0.86 + (1.06 - 0.86) * lift_amt
    } else if it.matched {
        1.06
    } else {
        1.0 + 0.06 * lift_amt
    };
    let interact_scale = if is_pressed {
        model.press_scale
    } else {
        1.0
    };
    let total_scale = wave_s * base_scale * interact_scale * anim_s;

    let ir = it.icon_rect;
    let cx = ir.x + ir.w * 0.5;
    let cy = ir.y + ir.h * 0.5 + wave_y;
    let xform = Matrix3x2 {
        M11: total_scale,
        M12: 0.0,
        M21: 0.0,
        M22: total_scale,
        M31: parallax_xy.0 + dx + cx * (1.0 - total_scale),
        M32: parallax_xy.1 + dy + (cy - wave_y) * (1.0 - total_scale) + wave_y,
    };
    ctx.SetTransform(&xform);

    let theme = model.theme;

    // 1. Windows-style hover / selection frame around icon + label
    let hr = it.hit_rect;
    if is_sel {
        if let Some(b) = d2d.brush_with(theme.tile_selected.with_alpha(theme.tile_selected.a * final_alpha)) {
            ctx.FillRoundedRectangle(&round_rect_f(hr.x, hr.y, hr.w, hr.h, 4.0), b);
        }
        if let Some(b) = d2d.brush_with(theme.tile_selected_border.with_alpha(theme.tile_selected_border.a * final_alpha)) {
            ctx.DrawRoundedRectangle(
                &round_rect_f(hr.x + 0.5, hr.y + 0.5, hr.w - 1.0, hr.h - 1.0, 4.0),
                b,
                1.0,
                None,
            );
        }
    } else if is_hov || is_prev_hov {
        let frame_a = final_alpha * lift_amt.clamp(0.0, 1.0);
        if let Some(b) = d2d.brush_with(theme.float_frame_bg.with_alpha(theme.float_frame_bg.a * frame_a)) {
            ctx.FillRoundedRectangle(&round_rect_f(hr.x, hr.y, hr.w, hr.h, 3.0), b);
        }
        if let Some(b) = d2d.brush_with(theme.float_frame_border.with_alpha(theme.float_frame_border.a * frame_a)) {
            ctx.DrawRoundedRectangle(
                &round_rect_f(hr.x + 0.5, hr.y + 0.5, hr.w - 1.0, hr.h - 1.0, 3.0),
                b,
                1.0,
                None,
            );
        }
    } else if !it.recommended_tag.is_empty() {
        if let Some(b) = d2d.brush_with(theme.accent_soft.with_alpha(0.30 * final_alpha)) {
            ctx.FillRoundedRectangle(&round_rect_f(hr.x, hr.y, hr.w, hr.h, 8.0), b);
        }
        if let Some(b) = d2d.brush_with(theme.accent.with_alpha(0.75 * final_alpha)) {
            ctx.DrawRoundedRectangle(
                &round_rect_f(hr.x + 0.5, hr.y + 0.5, hr.w - 1.0, hr.h - 1.0, 8.0),
                b,
                1.2,
                None,
            );
        }
    }

    // 2. Soft floating elliptical contact shadow beneath icon (cached GPU bitmap)
    let sh_rx = ir.w * (if it.is_hero { 0.36 } else { 0.38 });
    let sh_ry = if it.is_hero { 9.0 } else { 6.5 };
    let sh_alpha = (0.36 + 0.14 * lift_amt) * final_alpha;
    d2d.draw_shadow_ellipse(
        ir.x + ir.w * 0.5,
        ir.y + ir.h + (if it.is_hero { 4.0 } else { 2.0 }),
        sh_rx,
        sh_ry,
        sh_alpha,
    );

    // 3. Sharp native shell icon
    paint_item_icon(d2d, ctx, &it.item, ir.x, ir.y, ir.w, final_alpha, theme);

    // Subtle mint indicator dot if pinned to permanent desktop
    if it.is_desktop_item && model.desktop_visible_set.contains(&it.item.path_key()) {
        let dot_r = if it.is_hero { 3.5 } else { 2.5 };
        if let Some(b) = d2d.brush_with(theme.mint.with_alpha(final_alpha)) {
            ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: ir.x + ir.w - 2.0,
                        y: ir.y + 4.0,
                    },
                    radiusX: dot_r,
                    radiusY: dot_r,
                },
                b,
            );
        }
    }

    // 4. Label printed directly on wallpaper with optical halo (precomputed display_name, clipped!)
    let lr = it.label_rect;
    let style = if it.is_hero {
        TextStyleId::HeroTitle
    } else {
        TextStyleId::FloatTitle
    };

    d2d.draw_text_optical_halo(
        style,
        &it.display_name,
        rect_f(lr.x, lr.y, lr.w, lr.h),
        theme.ink_primary.with_alpha(theme.ink_primary.a * final_alpha),
        theme.halo_shadow.with_alpha(theme.halo_shadow.a * final_alpha),
    );

    if !it.sub_hint.is_empty() {
        let sub_y = if it.is_hero {
            lr.y + lr.h + 1.0
        } else {
            lr.y + lr.h - 1.0
        };
        d2d.draw_text_clipped(
            &it.sub_hint,
            &d2d.formats.float_sub,
            rect_f(lr.x - 4.0, sub_y, lr.w + 8.0, 16.0),
            theme.ink_secondary.with_alpha(0.92 * final_alpha),
        );
    }

    if !it.recommended_tag.is_empty() {
        let tag_txt = if it.alt_count > 0 {
            format!("{} · {}同", it.recommended_tag, it.alt_count + 1)
        } else {
            it.recommended_tag.to_string()
        };
        let bw = (d2d.measure_text_width(10, &tag_txt, &d2d.formats.badge) + 12.0)
            .clamp(44.0, if it.is_hero { 118.0 } else { 90.0 });
        let bx = (ir.x + ir.w * 0.5 - bw * 0.5).clamp(hr.x + 2.0, hr.x + hr.w - bw - 2.0);
        let by = (ir.y - if it.is_hero { 11.0 } else { 8.0 }).max(hr.y - 4.0);
        if let Some(b) = d2d.brush_with(theme.accent.with_alpha(0.94 * final_alpha)) {
            ctx.FillRoundedRectangle(&round_rect_f(bx, by, bw, 16.0, 8.0), b);
        }
        d2d.draw_text(
            &tag_txt,
            &d2d.formats.badge,
            rect_f(bx, by, bw, 16.0),
            Rgba::new(1.0, 1.0, 1.0, final_alpha),
        );
    }
}

unsafe fn paint_exiting_item(
    d2d: &D2dContext,
    ctx: &ID2D1DeviceContext,
    ex: &ExitingItemPose,
    model: &PaintModel<'_>,
    parallax_xy: (f32, f32),
    ease: f32,
) {
    let fa = ex.alpha * ease;
    if fa <= 0.02 {
        return;
    }
    let cx = ex.x + ex.icon_w * 0.5;
    let cy = ex.y + ex.icon_w * 0.5;
    let s = ex.scale;
    let xform = Matrix3x2 {
        M11: s,
        M12: 0.0,
        M21: 0.0,
        M22: s,
        M31: parallax_xy.0 + cx * (1.0 - s),
        M32: parallax_xy.1 + cy * (1.0 - s),
    };
    ctx.SetTransform(&xform);
    let theme = model.theme;
    paint_item_icon(d2d, ctx, &ex.item, ex.x, ex.y, ex.icon_w, fa, theme);
    let style = if ex.is_hero {
        TextStyleId::HeroTitle
    } else {
        TextStyleId::FloatTitle
    };
    let name = display_item_name(&ex.item);
    let lx = ex.x + (ex.icon_w - ex.label_w) * 0.5;
    let ly = ex.y + ex.icon_w + if ex.is_hero { 8.0 } else { 5.0 };
    d2d.draw_text_optical_halo(
        style,
        &name,
        rect_f(lx, ly, ex.label_w, ex.label_h),
        theme.ink_primary.with_alpha(theme.ink_primary.a * fa),
        theme.halo_shadow.with_alpha(theme.halo_shadow.a * fa),
    );
}

unsafe fn paint_drag_overlay(
    d2d: &D2dContext,
    ctx: &ID2D1DeviceContext,
    ds: &DragOverlayState,
    model: &PaintModel<'_>,
    _parallax_xy: (f32, f32),
) {
    let theme = model.theme;
    if let Some(slot) = ds.drop_slot_rect {
        if let Some(b) = d2d.brush_with(theme.accent.with_alpha(0.85)) {
            ctx.FillRoundedRectangle(
                &round_rect_f(slot.x - 5.0, slot.y + 4.0, 3.0, (slot.h - 8.0).max(20.0), 1.5),
                b,
            );
        }
    }

    let size = ds.icon_size * 1.12;
    let ix = ds.cursor_x - size * 0.5;
    let iy = ds.cursor_y - size * 0.5 - 6.0;
    let pad = 10.0;
    let pill = round_rect_f(ix - pad, iy - pad, size + pad * 2.0, size + pad * 2.0 + 24.0, 12.0);
    if let Some(b) = d2d.brush_with(theme.shadow) {
        ctx.FillRoundedRectangle(
            &round_rect_f(ix - pad - 2.0, iy - pad + 7.0, size + pad * 2.0 + 4.0, size + pad * 2.0 + 24.0, 14.0),
            b,
        );
    }
    if let Some(b) = d2d.brush_with(theme.pill_surface.with_alpha(0.90)) {
        ctx.FillRoundedRectangle(&pill, b);
    }
    if let Some(b) = d2d.brush_with(theme.accent) {
        ctx.DrawRoundedRectangle(&pill, b, 1.5, None);
    }
    paint_item_icon(d2d, ctx, &ds.item, ix, iy, size, 0.98, theme);
    let label = display_item_name(&ds.item);
    d2d.draw_text_clipped(
        &label,
        &d2d.formats.float_title,
        rect_f(ix - pad + 4.0, iy + size + 3.0, size + pad * 2.0 - 8.0, 22.0),
        theme.ink_primary,
    );
}

unsafe fn paint_focus_label(
    d2d: &D2dContext,
    ctx: &ID2D1DeviceContext,
    model: &PaintModel<'_>,
    ease: f32,
) {
    if model.preview_item.is_some() || model.drag_state.is_some() || ease < 0.85 {
        return;
    }
    let HitTarget::Item(idx) = model.hover else {
        return;
    };
    let Some(it) = model.layout.items.get(idx) else {
        return;
    };
    let full_name = &it.display_name;
    let style = if it.is_hero {
        TextStyleId::HeroTitle
    } else {
        TextStyleId::FloatTitle
    };
    if !d2d.text_overflows_box(style, full_name, it.label_rect.w, it.label_rect.h) {
        return;
    }

    let fa = (ease * model.focus_label_pose.2).clamp(0.0, 1.0);
    if fa <= 0.02 {
        return;
    }

    let theme = model.theme;
    let max_text_w = (model.layout.width - 96.0).clamp(180.0, 480.0);
    let (tw, th) = d2d.measure_wrapped_box(full_name, &d2d.formats.focus_label, max_text_w);
    let pw = (tw + 32.0).clamp(140.0, max_text_w + 32.0);
    let ph = (th + 18.0).clamp(36.0, 118.0);
    let px = (model.focus_label_pose.0 - pw * 0.5).clamp(24.0, (model.layout.width - pw - 24.0).max(24.0));
    let mut py = model.focus_label_pose.1 + 8.0;
    if py + ph > model.layout.height - 20.0 {
        py = (it.hit_rect.y - ph - 8.0).max(20.0);
    }

    if let Some(b) = d2d.brush_with(theme.shadow.with_alpha(theme.shadow.a * fa)) {
        ctx.FillRoundedRectangle(&round_rect_f(px - 2.0, py + 5.0, pw + 4.0, ph + 2.0, 12.0), b);
    }
    if let Some(b) = d2d.brush_with(theme.pill_surface.with_alpha(0.95 * fa)) {
        ctx.FillRoundedRectangle(&round_rect_f(px, py, pw, ph, 10.0), b);
    }
    if let Some(b) = d2d.brush_with(theme.pill_border.with_alpha(theme.pill_border.a * fa)) {
        ctx.DrawRoundedRectangle(&round_rect_f(px + 0.5, py + 0.5, pw - 1.0, ph - 1.0, 10.0), b, 1.0, None);
    }
    d2d.draw_text_clipped(
        full_name,
        &d2d.formats.focus_label,
        rect_f(px + 14.0, py + 7.0, pw - 28.0, ph - 14.0),
        theme.ink_primary.with_alpha(theme.ink_primary.a * fa),
    );
}

unsafe fn paint_item_icon(
    d2d: &D2dContext,
    ctx: &ID2D1DeviceContext,
    item: &DesktopItem,
    icon_x: f32,
    icon_y: f32,
    icon_size: f32,
    alpha: f32,
    theme: Theme,
) {
    let key = item.path_key();
    if let Some(bmp) = d2d.icons.get(&key) {
        let dest: D2D_RECT_F = rect_f(icon_x, icon_y, icon_size, icon_size);
        ctx.DrawBitmap(
            bmp,
            Some(&dest),
            alpha,
            D2D1_INTERPOLATION_MODE_LINEAR,
            None,
            None,
        );
    } else {
        let (bg_c, fg_c) = theme.badge_colors(item.category);
        if let Some(b) = d2d.brush_with(bg_c.with_alpha(bg_c.a * alpha)) {
            ctx.FillRoundedRectangle(
                &round_rect_f(
                    icon_x + 2.0,
                    icon_y + 2.0,
                    icon_size - 4.0,
                    icon_size - 4.0,
                    (icon_size * 0.22).max(8.0),
                ),
                b,
            );
        }
        d2d.draw_text(
            item.category.short_tag(),
            &d2d.formats.badge,
            rect_f(icon_x, icon_y, icon_size, icon_size),
            fg_c.with_alpha(fg_c.a * alpha),
        );
    }
}

unsafe fn paint_preview_sheet(
    d2d: &D2dContext,
    ctx: &ID2D1DeviceContext,
    model: &PaintModel<'_>,
    sheet: &PreviewSheetLayout,
    alpha: f32,
) {
    let theme = model.theme;
    let Some(item) = model.preview_item else {
        return;
    };

    let p = sheet.panel;
    if let Some(b) = d2d.brush_with(theme.shadow) {
        ctx.FillRoundedRectangle(
            &round_rect_f(p.x - 3.0, p.y + 8.0, p.w + 6.0, p.h + 4.0, 16.0),
            b,
        );
    }
    if let Some(b) = d2d.brush_with(theme.preview_surface.with_alpha(theme.preview_surface.a * alpha)) {
        ctx.FillRoundedRectangle(&round_rect_f(p.x, p.y, p.w, p.h, 14.0), b);
    }
    if let Some(b) = d2d.brush_with(theme.pill_border.with_alpha(theme.pill_border.a * alpha)) {
        ctx.DrawRoundedRectangle(
            &round_rect_f(p.x + 0.5, p.y + 0.5, p.w - 1.0, p.h - 1.0, 14.0),
            b,
            1.0,
            None,
        );
    }

    paint_item_icon(d2d, ctx, item, p.x + 18.0, p.y + 18.0, 52.0, alpha, theme);

    d2d.draw_text_shadowed_cached(
        TextStyleId::PreviewTitle,
        &item.name,
        rect_f(p.x + 82.0, p.y + 18.0, p.w - 134.0, 28.0),
        theme.ink_primary,
        None,
    );
    let sub = item.format_meta(model.now_unix);
    d2d.draw_text(
        &sub,
        &d2d.formats.card_meta,
        rect_f(p.x + 82.0, p.y + 48.0, p.w - 134.0, 18.0),
        theme.ink_muted,
    );

    let cb = sheet.close_btn;
    if let Some(b) = d2d.brush_with(if model.hover == HitTarget::PreviewClose {
        theme.tile_selected
    } else {
        theme.float_frame_bg
    }) {
        ctx.FillRoundedRectangle(&round_rect_f(cb.x, cb.y, cb.w, cb.h, 14.0), b);
    }
    d2d.draw_text(
        "×",
        &d2d.formats.chip,
        rect_f(cb.x, cb.y - 1.0, cb.w, cb.h),
        theme.ink_secondary,
    );

    let mb = sheet.media_box;
    if let Some(b) = d2d.brush_with(theme.float_frame_bg) {
        ctx.FillRoundedRectangle(&round_rect_f(mb.x, mb.y, mb.w, mb.h, 10.0), b);
    }

    let key = item.path_key();
    if let Some(snippet) = model.preview_text {
        d2d.draw_text(
            snippet,
            &d2d.formats.preview_body,
            rect_f(mb.x + 12.0, mb.y + 10.0, mb.w - 24.0, mb.h - 20.0),
            theme.ink_primary,
        );
    } else if let Some((pk, bmp)) = &d2d.preview_bitmap {
        if pk == &key {
            let sz = bmp.GetSize();
            let pad = 12.0;
            let avail_w = (mb.w - pad * 2.0).max(32.0);
            let avail_h = (mb.h - pad * 2.0).max(32.0);
            let scale = (avail_w / sz.width.max(1.0))
                .min(avail_h / sz.height.max(1.0))
                .min(1.0);
            let dw = sz.width * scale;
            let dh = sz.height * scale;
            let dx = mb.x + (mb.w - dw) * 0.5;
            let dy = mb.y + (mb.h - dh) * 0.5;
            let dest = rect_f(dx, dy, dw, dh);
            ctx.DrawBitmap(
                bmp,
                Some(&dest),
                alpha,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
        }
    } else {
        let path_txt = format!("路径：{}", item.path.display());
        let size_txt = if item.is_dir {
            "文件夹".to_string()
        } else {
            format!("大小：{}", format_size(item.size_bytes))
        };
        let info = format!("{path_txt}\n{size_txt}");
        d2d.draw_text(
            &info,
            &d2d.formats.preview_body,
            rect_f(mb.x + 14.0, mb.y + 14.0, mb.w - 28.0, mb.h - 28.0),
            theme.ink_secondary,
        );
    }

    paint_action_btn(
        d2d,
        ctx,
        sheet.open_btn,
        "打开",
        true,
        model.hover == HitTarget::PreviewOpen,
        theme,
    );
    paint_action_btn(
        d2d,
        ctx,
        sheet.reveal_btn,
        "打开所在目录",
        false,
        model.hover == HitTarget::PreviewReveal,
        theme,
    );
    if let Some(dp) = sheet.desktop_pin_btn {
        let on_desk = model.desktop_visible_set.contains(&item.path_key());
        paint_action_btn(
            d2d,
            ctx,
            dp,
            if on_desk { "取消常驻" } else { "桌面常驻" },
            false,
            model.hover == HitTarget::PreviewDesktopPin,
            theme,
        );
    }
    paint_action_btn(
        d2d,
        ctx,
        sheet.pin_btn,
        if item.pinned { "取消置顶" } else { "置顶常用" },
        false,
        model.hover == HitTarget::PreviewPin,
        theme,
    );
}

unsafe fn paint_action_btn(
    d2d: &D2dContext,
    ctx: &ID2D1DeviceContext,
    rect: RectF,
    label: &str,
    primary: bool,
    hovered: bool,
    theme: Theme,
) {
    let bg = if primary {
        theme.accent_soft
    } else if hovered {
        theme.tile_selected
    } else {
        theme.float_frame_bg
    };
    let border = if primary {
        theme.tile_selected_border
    } else {
        theme.pill_border
    };
    if let Some(b) = d2d.brush_with(bg) {
        ctx.FillRoundedRectangle(&round_rect_f(rect.x, rect.y, rect.w, rect.h, 8.0), b);
    }
    if let Some(b) = d2d.brush_with(border) {
        ctx.DrawRoundedRectangle(&round_rect_f(rect.x + 0.5, rect.y + 0.5, rect.w - 1.0, rect.h - 1.0, 8.0), b, 1.0, None);
    }
    d2d.draw_text(
        label,
        &d2d.formats.status,
        rect_f(rect.x, rect.y, rect.w, rect.h),
        theme.ink_primary,
    );
}

unsafe fn paint_toast_pill(
    d2d: &D2dContext,
    ctx: &ID2D1DeviceContext,
    model: &PaintModel<'_>,
    text: &str,
    alpha: f32,
) {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.01 || text.is_empty() {
        return;
    }
    let theme = model.theme;
    let s = model.layout.scale;
    let text_w = d2d.measure_text_width(9, text, &d2d.formats.status);
    let pad_x = 18.0 * s;
    let dot_d = 7.0 * s;
    let dot_gap = 9.0 * s;
    let pill_w = (text_w + pad_x * 2.0 + dot_d + dot_gap)
        .clamp(140.0 * s, (model.layout.width - 80.0).max(200.0));
    let pill_h = 34.0 * s;
    let slide_y = (1.0 - a) * 10.0 * s;
    let x = (model.layout.width - pill_w) * 0.5;
    let y = model.layout.height - pill_h - 26.0 * s + slide_y;
    let rad = pill_h * 0.5;

    if let Some(b) = d2d.brush_with(theme.shadow.with_alpha(theme.shadow.a * 0.7 * a)) {
        ctx.FillRoundedRectangle(
            &round_rect_f(x - 1.0, y + 4.0, pill_w + 2.0, pill_h + 2.0, rad + 1.0),
            b,
        );
    }
    if let Some(b) = d2d.brush_with(theme.pill_surface.with_alpha((theme.pill_surface.a.max(0.84)) * a)) {
        ctx.FillRoundedRectangle(&round_rect_f(x, y, pill_w, pill_h, rad), b);
    }
    if let Some(b) = d2d.brush_with(theme.pill_rim.with_alpha(theme.pill_rim.a * 0.85 * a)) {
        ctx.DrawRoundedRectangle(
            &round_rect_f(x + 0.75, y + 0.75, pill_w - 1.5, pill_h - 1.5, rad - 0.75),
            b,
            1.0,
            None,
        );
    }
    if let Some(b) = d2d.brush_with(theme.accent.with_alpha(0.95 * a)) {
        ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: x + pad_x + dot_d * 0.5,
                    y: y + pill_h * 0.5,
                },
                radiusX: dot_d * 0.5,
                radiusY: dot_d * 0.5,
            },
            b,
        );
    }
    let tx = x + pad_x + dot_d + dot_gap;
    let tw = (pill_w - (tx - x) - pad_x + 4.0).max(40.0);
    d2d.draw_text(
        text,
        &d2d.formats.status,
        rect_f(tx, y + 1.0, tw, pill_h - 2.0),
        theme.ink_primary.with_alpha(theme.ink_primary.a * a),
    );
}
