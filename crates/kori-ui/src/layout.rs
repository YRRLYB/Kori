use kori_core::DesktopItem;

#[derive(Debug, Clone, Copy, Default)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FloatFilter {
    All,
    Tools,
    Games,
    Files,
    Recent,
}

impl FloatFilter {
    pub const ALL: [FloatFilter; 5] = [
        FloatFilter::All,
        FloatFilter::Tools,
        FloatFilter::Games,
        FloatFilter::Files,
        FloatFilter::Recent,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            FloatFilter::All => "全部",
            FloatFilter::Tools => "应用",
            FloatFilter::Games => "游戏",
            FloatFilter::Files => "文件",
            FloatFilter::Recent => "最近",
        }
    }
}

#[derive(Debug, Clone)]
pub struct FloatSourceItem {
    pub item: DesktopItem,
    pub is_desktop_item: bool,
    pub dim: bool,
    pub matched: bool,
    pub recommended_tag: &'static str,
    pub alt_count: u16,
    pub sub_hint: String,
}

impl FloatSourceItem {
    pub fn desktop(item: DesktopItem, dim: bool, matched: bool) -> Self {
        Self {
            item,
            is_desktop_item: true,
            dim,
            matched,
            recommended_tag: "",
            alt_count: 0,
            sub_hint: String::new(),
        }
    }
}

pub struct FloatClusterInput<'a> {
    pub title: &'static str,
    pub items: &'a [FloatSourceItem],
}

#[derive(Debug, Clone)]
pub struct FloatItemLayout {
    pub item_index: usize,
    pub item: DesktopItem,
    pub display_name: String,
    pub is_desktop_item: bool,
    pub is_hero: bool,
    pub dim: bool,
    pub matched: bool,
    pub recommended_tag: &'static str,
    pub alt_count: u16,
    pub sub_hint: String,
    pub cluster_idx: i32,
    pub col: usize,
    pub row: usize,
    pub icon_rect: RectF,
    pub label_rect: RectF,
    pub hit_rect: RectF,
    pub cx: f32,
    pub cy: f32,
}

#[derive(Debug, Clone)]
pub struct ChipLayout {
    pub filter: FloatFilter,
    pub rect: RectF,
}

#[derive(Debug, Clone)]
pub struct ClusterHeaderLayout {
    pub raw_title: &'static str,
    pub title: String,
    pub cluster_idx: i32,
    pub rect: RectF,
}

#[derive(Debug, Clone)]
pub struct PreviewSheetLayout {
    pub panel: RectF,
    pub media_box: RectF,
    pub open_btn: RectF,
    pub reveal_btn: RectF,
    pub desktop_pin_btn: Option<RectF>,
    pub pin_btn: RectF,
    pub close_btn: RectF,
}

#[derive(Debug, Clone)]
pub struct UiLayout {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub is_searching: bool,
    pub search_box: RectF,
    pub search_clear_btn: RectF,
    pub chips_box: RectF,
    pub chips: Vec<ChipLayout>,
    pub status_rect: RectF,
    pub status_clean_btn: RectF,
    pub status_theme_btn: RectF,
    pub hero_rule: Option<RectF>,
    pub hero_zone_bottom: f32,
    pub cluster_headers: Vec<ClusterHeaderLayout>,
    pub cluster_zones: Vec<(i32, &'static str, RectF)>,
    pub haze_rect: RectF,
    pub protect_rect: RectF,
    pub items: Vec<FloatItemLayout>,
    pub cols_count: usize,
    pub preview_sheet: Option<PreviewSheetLayout>,
}

pub fn display_item_name(item: &DesktopItem) -> String {
    if !item.is_dir
        && !item.ext.is_empty()
        && !matches!(
            item.ext.to_ascii_lowercase().as_str(),
            "lnk" | "url" | "appref-ms" | "exe"
        )
        && !item.name.contains('.')
    {
        format!("{}.{}", item.name, item.ext)
    } else {
        item.name.clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitTarget {
    None,
    SearchBox,
    SearchClear,
    Chip(usize),
    StatusClean,
    StatusTheme,
    Item(usize),
    PreviewOpen,
    PreviewReveal,
    PreviewDesktopPin,
    PreviewPin,
    PreviewClose,
    PreviewBackdrop,
}

pub fn compute_layout(
    width: f32,
    height: f32,
    search_w_current: f32,
    is_searching: bool,
    hero: &[FloatSourceItem],
    clusters: &[FloatClusterInput<'_>],
    has_query: bool,
    preview_item_idx: Option<usize>,
    preview_is_desktop: bool,
) -> UiLayout {
    let s = (width / 2560.0).clamp(0.66, 1.0);
    let margin_x = ((width * 0.11).min(296.0)).max(36.0);
    let margin_y = (64.0 * s).max(28.0);
    let content_w = (width - margin_x * 2.0).max(520.0);
    let left = margin_x;

    let cap_h = (50.0 * s).clamp(42.0, 50.0);
    let sw = search_w_current.clamp(320.0, (content_w * 0.56).max(360.0));

    let hero_icon = (96.0 * s).clamp(64.0, 96.0);
    let hero_cell = (156.0 * s).clamp(108.0, 156.0);
    let hero_gap = (18.0 * s).clamp(10.0, 18.0);
    let hero_name_h = if is_searching {
        (56.0 * s).clamp(46.0, 56.0)
    } else {
        (48.0 * s).clamp(38.0, 48.0)
    };

    let icon_sm = (48.0 * s).clamp(36.0, 48.0);
    let cell_w = if is_searching {
        (92.0 * s).clamp(72.0, 96.0)
    } else {
        (80.0 * s).clamp(64.0, 80.0)
    };
    let mut cell_h = if is_searching {
        (102.0 * s).clamp(84.0, 102.0)
    } else {
        (86.0 * s).clamp(72.0, 86.0)
    };
    let mut cluster_gap = (22.0 * s).clamp(14.0, 22.0);

    let active_clusters: Vec<&FloatClusterInput<'_>> =
        clusters.iter().filter(|c| !c.items.is_empty()).collect();
    let show_cluster_headers = active_clusters.len() > 1 || is_searching;
    let header_h = if show_cluster_headers {
        (22.0 * s).clamp(18.0, 24.0)
    } else {
        0.0
    };
    let cols = ((content_w / cell_w).floor() as usize).max(4);

    // Pre-check vertical fit so 88+ items always sit cleanly on one screen with zero vertical scroll
    let mut total_cluster_rows = 0usize;
    for cl in &active_clusters {
        total_cluster_rows += (cl.items.len() + cols - 1) / cols;
    }
    let hero_block_h = if hero.is_empty() {
        0.0
    } else {
        hero_icon + hero_name_h + 18.0 * s + 26.0 * s
    };
    let headers_total_h = active_clusters.len() as f32 * header_h;
    let fixed_top_h = cap_h + 30.0 * s + hero_block_h + headers_total_h;
    let gaps_h = active_clusters.len().saturating_sub(1) as f32 * cluster_gap;
    let avail_h = (height - margin_y * 2.0).max(260.0);
    if total_cluster_rows > 0 {
        let needed = fixed_top_h + total_cluster_rows as f32 * cell_h + gaps_h;
        if needed > avail_h {
            let remaining = (avail_h - fixed_top_h).max(120.0);
            let factor = (remaining / (total_cluster_rows as f32 * cell_h + gaps_h)).clamp(0.68, 1.0);
            cell_h = (cell_h * factor).max(icon_sm + 24.0);
            cluster_gap = (cluster_gap * factor).max(10.0);
        }
    }

    let chip_h = (28.0 * s).clamp(24.0, 30.0);
    let chip_widths: Vec<f32> = FloatFilter::ALL
        .iter()
        .map(|f| (f.label().chars().count() as f32 * 14.0 * s + 16.0).max(40.0))
        .collect();
    let chips_total_w: f32 = chip_widths.iter().sum::<f32>() + (chip_widths.len().saturating_sub(1) as f32) * 10.0 * s;
    let chips_inline =
        ((width + sw) * 0.5 + 24.0 * s + chips_total_w + 300.0 * s) <= left + content_w;

    let build = |top: f32| -> (UiLayout, f32) {
        let sx = ((width - sw) * 0.5).round();
        let search_box = RectF::new(sx, top, sw, cap_h);
        let clear_s = (24.0 * s).clamp(20.0, 26.0);
        let search_clear_btn = if has_query {
            RectF::new(
                search_box.x + search_box.w - clear_s - 14.0,
                search_box.y + (cap_h - clear_s) * 0.5,
                clear_s,
                clear_s,
            )
        } else {
            RectF::default()
        };

        let (chips_x, chips_y) = if chips_inline {
            (search_box.x + search_box.w + 24.0 * s, top + (cap_h - chip_h) * 0.5)
        } else {
            ((width - chips_total_w) * 0.5, top + cap_h + 10.0 * s)
        };
        let chips_box = RectF::new(chips_x, chips_y, chips_total_w, chip_h);
        let mut chips = Vec::with_capacity(FloatFilter::ALL.len());
        let mut cx_cur = chips_x;
        for (i, &flt) in FloatFilter::ALL.iter().enumerate() {
            let w = chip_widths[i];
            chips.push(ChipLayout {
                filter: flt,
                rect: RectF::new(cx_cur, chips_y, w, chip_h),
            });
            cx_cur += w + 10.0 * s;
        }

        let status_w = (360.0 * s).clamp(240.0, 420.0);
        let status_rect = RectF::new(
            left + content_w - status_w,
            top + (cap_h - 22.0) * 0.5,
            status_w,
            22.0,
        );
        let status_theme_btn = RectF::new(status_rect.x + status_rect.w - 86.0, status_rect.y - 2.0, 86.0, 26.0);
        let status_clean_btn = RectF::new(status_theme_btn.x - 94.0, status_rect.y - 2.0, 84.0, 26.0);

        let mut y = if chips_inline {
            top + cap_h + 30.0 * s
        } else {
            chips_y + chip_h + 22.0 * s
        };

        let mut items_out = Vec::new();
        let mut hero_rule = None;
        let mut hero_zone_bottom = y;
        let mut cluster_headers = Vec::new();
        let mut cluster_zones = Vec::new();

        if !hero.is_empty() {
            let hw = ((content_w - (hero.len().saturating_sub(1) as f32) * hero_gap)
                / hero.len() as f32)
                .min(hero_cell);
            let total_w = hw * hero.len() as f32 + (hero.len().saturating_sub(1) as f32) * hero_gap;
            let hx = left + (content_w - total_w) * 0.5;
            for (i, src) in hero.iter().enumerate() {
                let ix = hx + i as f32 * (hw + hero_gap) + (hw - hero_icon) * 0.5;
                let iy = y;
                let icon_rect = RectF::new(ix, iy, hero_icon, hero_icon);
                let label_w = (154.0 * s).clamp(100.0, 158.0);
                let label_h = if src.sub_hint.is_empty() {
                    hero_name_h.max(38.0)
                } else {
                    (hero_name_h - 14.0).max(24.0)
                };
                let label_rect = RectF::new(
                    ix + (hero_icon - label_w) * 0.5,
                    iy + hero_icon + 8.0 * s,
                    label_w,
                    label_h,
                );
                let hit_x = (ix - 14.0 * s).min(label_rect.x);
                let hit_r = (ix + hero_icon + 14.0 * s).max(label_rect.x + label_rect.w);
                let hit_y = iy - 12.0 * s;
                let extra_sub = if src.sub_hint.is_empty() { 6.0 * s } else { 18.0 * s };
                let hit_rect = RectF::new(
                    hit_x,
                    hit_y,
                    (hit_r - hit_x).max(hero_icon + 20.0 * s),
                    (label_rect.y + label_rect.h - hit_y + extra_sub).max(hero_icon + 56.0 * s),
                );
                let idx = items_out.len();
                items_out.push(FloatItemLayout {
                    item_index: idx,
                    display_name: display_item_name(&src.item),
                    item: src.item.clone(),
                    is_desktop_item: src.is_desktop_item,
                    is_hero: true,
                    dim: src.dim,
                    matched: src.matched,
                    recommended_tag: src.recommended_tag,
                    alt_count: src.alt_count,
                    sub_hint: src.sub_hint.clone(),
                    cluster_idx: -1,
                    col: i,
                    row: 0,
                    icon_rect,
                    label_rect,
                    hit_rect,
                    cx: ix + hero_icon * 0.5,
                    cy: iy + hero_icon * 0.5,
                });
            }
            y += hero_icon + hero_name_h + 18.0 * s;
            let rw = content_w.min(620.0);
            hero_rule = Some(RectF::new(((width - rw) * 0.5).round(), y, rw, 2.0));
            y += 26.0 * s;
            hero_zone_bottom = y - 10.0 * s;
        }

        for (ci, cl) in active_clusters.iter().enumerate() {
            let rows = (cl.items.len() + cols - 1) / cols;
            let bw = content_w.min(cols as f32 * cell_w);
            let bx = left + (content_w - bw) * 0.5;
            let zone_top = y;
            if show_cluster_headers {
                cluster_headers.push(ClusterHeaderLayout {
                    raw_title: cl.title,
                    title: format!("{} · {}", cl.title, cl.items.len()),
                    cluster_idx: ci as i32,
                    rect: RectF::new(bx, y, bw, header_h - 4.0 * s),
                });
                y += header_h;
            }
            for (i, src) in cl.items.iter().enumerate() {
                let col = i % cols;
                let row = i / cols;
                let ix = bx + col as f32 * cell_w + (cell_w - icon_sm) * 0.5;
                let iy = y + row as f32 * cell_h;
                let icon_rect = RectF::new(ix, iy, icon_sm, icon_sm);
                let label_w = if src.sub_hint.is_empty() {
                    (74.0 * s).clamp(58.0, 76.0)
                } else {
                    (cell_w - 6.0).max(66.0)
                };
                let label_rect = RectF::new(
                    ix + (icon_sm - label_w) * 0.5,
                    iy + icon_sm + 5.0 * s,
                    label_w,
                    (34.0 * s).max(32.5),
                );
                let hit_x = bx + col as f32 * cell_w + 1.0;
                let hit_y = iy - 6.0 * s;
                let extra_sub = if src.sub_hint.is_empty() { 4.0 * s } else { 16.0 * s };
                let hit_rect = RectF::new(
                    hit_x,
                    hit_y,
                    (cell_w - 2.0).max(icon_sm + 16.0 * s),
                    (label_rect.y + label_rect.h - hit_y + extra_sub).max(icon_sm + 43.0 * s),
                );
                let idx = items_out.len();
                items_out.push(FloatItemLayout {
                    item_index: idx,
                    display_name: display_item_name(&src.item),
                    item: src.item.clone(),
                    is_desktop_item: src.is_desktop_item,
                    is_hero: false,
                    dim: src.dim,
                    matched: src.matched,
                    recommended_tag: src.recommended_tag,
                    alt_count: src.alt_count,
                    sub_hint: src.sub_hint.clone(),
                    cluster_idx: ci as i32,
                    col,
                    row,
                    icon_rect,
                    label_rect,
                    hit_rect,
                    cx: ix + icon_sm * 0.5,
                    cy: iy + icon_sm * 0.5,
                });
            }
            let zone_bottom = y + rows as f32 * cell_h;
            cluster_zones.push((
                ci as i32,
                cl.title,
                RectF::new(bx - 16.0, zone_top, bw + 32.0, (zone_bottom - zone_top).max(40.0)),
            ));
            y = zone_bottom
                + if ci + 1 < active_clusters.len() {
                    cluster_gap
                } else {
                    0.0
                };
        }

        let protect_rect = RectF::new(left - 20.0, top, content_w + 40.0, (y - top + 20.0).max(140.0));
        let haze_rect = RectF::new(left - 60.0, top - 30.0, content_w + 120.0, (y - top + 70.0).max(180.0));

        let preview_sheet = preview_item_idx.and_then(|idx| {
            items_out.get(idx).map(|it| {
                let pw = 440.0f32.min(width - 48.0);
                let ph = 370.0f32.min(height - 64.0);
                let mut px = it.icon_rect.x + it.icon_rect.w + 26.0;
                if px + pw > width - 48.0 {
                    px = (it.icon_rect.x - pw - 26.0).max(24.0);
                }
                let py = (it.cy - ph * 0.5).clamp(40.0, (height - ph - 40.0).max(40.0));
                let panel = RectF::new(px, py, pw, ph);
                let close_btn = RectF::new(px + pw - 42.0, py + 14.0, 28.0, 28.0);
                let media_box = RectF::new(px + 18.0, py + 84.0, pw - 36.0, ph - 178.0);
                let by = py + ph - 48.0;
                let open_btn = RectF::new(px + 18.0, by, 72.0, 32.0);
                let reveal_btn = RectF::new(open_btn.x + 80.0, by, 118.0, 32.0);
                let _ = preview_is_desktop;
                let desktop_pin_btn = Some(RectF::new(reveal_btn.x + 126.0, by, 102.0, 32.0));
                let pin_btn = RectF::new(
                    reveal_btn.x + 126.0 + 102.0 + 8.0,
                    by,
                    82.0,
                    32.0,
                );
                PreviewSheetLayout {
                    panel,
                    media_box,
                    open_btn,
                    reveal_btn,
                    desktop_pin_btn,
                    pin_btn,
                    close_btn,
                }
            })
        });

        let layout = UiLayout {
            width,
            height,
            scale: s,
            is_searching,
            search_box,
            search_clear_btn,
            chips_box,
            chips,
            status_rect,
            status_clean_btn,
            status_theme_btn,
            hero_rule,
            hero_zone_bottom,
            cluster_headers,
            cluster_zones,
            haze_rect,
            protect_rect,
            items: items_out,
            cols_count: cols,
            preview_sheet,
        };
        (layout, y)
    };

    let (_, probe_bottom) = build(0.0);
    let top = ((height - probe_bottom) * 0.46)
        .clamp(margin_y, (height - margin_y - probe_bottom).max(margin_y))
        .round();
    build(top).0
}

pub fn hit_test(layout: &UiLayout, px: f32, py: f32) -> HitTarget {
    if let Some(sheet) = &layout.preview_sheet {
        if sheet.close_btn.contains(px, py) {
            return HitTarget::PreviewClose;
        }
        if sheet.open_btn.contains(px, py) {
            return HitTarget::PreviewOpen;
        }
        if sheet.reveal_btn.contains(px, py) {
            return HitTarget::PreviewReveal;
        }
        if let Some(dp) = sheet.desktop_pin_btn {
            if dp.contains(px, py) {
                return HitTarget::PreviewDesktopPin;
            }
        }
        if sheet.pin_btn.contains(px, py) {
            return HitTarget::PreviewPin;
        }
        return HitTarget::PreviewBackdrop;
    }

    if layout.status_theme_btn.contains(px, py) {
        return HitTarget::StatusTheme;
    }
    if layout.status_clean_btn.contains(px, py) {
        return HitTarget::StatusClean;
    }
    if layout.search_clear_btn.w > 0.0 && layout.search_clear_btn.contains(px, py) {
        return HitTarget::SearchClear;
    }
    if layout.search_box.contains(px, py) {
        return HitTarget::SearchBox;
    }

    for (idx, chip) in layout.chips.iter().enumerate() {
        if chip.rect.contains(px, py) {
            return HitTarget::Chip(idx);
        }
    }

    // Hero & matched items checked on top
    for it in &layout.items {
        if it.hit_rect.contains(px, py) {
            return HitTarget::Item(it.item_index);
        }
    }

    HitTarget::None
}
