# Kori · AI 交接文档与当前任务进度（AI Handoff README）

> 本文档整理自当前完整开发对话、代码实测结果与未完成的需求清单，专为交接给下一位 AI 继续开发与收尾而编写。  
> **当前仓库代码处于可编译、已验证的低 CPU 性能正式版状态**（最近一次对话中提出的 3 项新增交互修复**尚未落盘修改**，见第 4 节“待办任务与根因定位”）。

---

## 1. 项目概览与工作区结构

- **仓库根目录**：`E:\Code\Kori`
- **技术栈**：纯 Rust + Win32 + DirectComposition + Direct2D 1.1 + DirectWrite（`windows = "0.58"`，无 Electron/WebView）
- **Cargo 离线约束**：依赖均缓存于本地，**构建与测试必须带 `--offline`**；Cargo 产物目录位于 `D:\DevCache\cargo-target\release\kori.exe`，每次发布构建后必须同步复制到 `E:\Code\Kori\target\release\kori.exe`。

### 4 个 Crate 及关键文件清单

| Crate | 核心职责 | 关键源码路径 |
| :--- | :--- | :--- |
| `kori-core` | 应用状态持久化、规则分类、混合词法+128维向量检索引擎、壁纸主题配色 | `crates/kori-core/src/{state.rs, search.rs, vector_search.rs, theme.rs, model.rs, lib.rs}`<br>`crates/kori-core/tests/core_tests.rs` |
| `kori-shell` | 窗口最小化/恢复快照、原生桌面图标隐藏、右键Shell菜单、开机自启托管、托盘菜单、全盘后台向量索引 | `crates/kori-shell/src/{window_manager.rs, desktop_icons.rs, actions.rs, autostart.rs, tray.rs, pc_search.rs, lib.rs}` |
| `kori-ui` | 主浮动舞台窗体(`KoriDesktopWindow`)、桌面常驻小窗(`KoriDesktopStage`)、D2D/DWrite渲染、一屏自适应排版、物理弹簧 | `crates/kori-ui/src/{app_window.rs, desktop_stage.rs, layout.rs, paint.rs, d2d.rs, motion.rs}` |
| `kori-app` | 程序入口、守护进程拉起与异常兜底恢复（`--guardian` / `--show-first` / `--managed`） | `crates/kori-app/src/main.rs` |

---

## 2. 用户核心需求演进总结（按对话时间线）

1. **交互与防误退出**：点击纯空白壁纸隐藏面板，但绝不能因为误触或图标下方留白导致体验割裂；单屏完整展示所有图标，不允许上下滚动条；图标名称可读性高（双行省略 + 长名悬浮完整标签）。
2. **动态壁纸与系统无缝融合（v8 -> v9 正式版）**：
   - 唤出 Kori 时可一键自动最小化其它无关窗口，打开应用或退出后再恢复窗口状态。
   - **背景动态壁纸（Wallpaper Engine `wallpaper64.exe`）必须始终保持动态播放，不可暂停或被判全屏遮挡**（当前通过四周透明内边距实现，见 `app_window.rs` `compute_workarea_rect`）。
   - 隐藏原生桌面杂乱图标（托盘可开关“纯净桌面”），并支持右键任意文件“在桌面上常驻显示”到桌面小窗 `KoriDesktopStage`。
   - 搜索框实时全电脑预计算向量搜索（支持中英文与拼音首字母，输入文字过多时不可溢出边框）。
   - 强制开机自启与守护进程托管（Task Scheduler `KoriDesktopGuardian` + 注册表 `Run\Kori` + `--guardian`）。
3. **分组筛选动画、排序持久化与防拖动误退（v9.1）**：
   - Tab 筛选切换动画（全部 / 工具 / 游戏 / 文件 / 近期）、自定义拖拽排序永久持久化（`custom_order` / `hero_paths` / `stage_origin`）。
   - 修复按住图标上下左右拖动时松手误退出控制面的问题（调整 `ReleaseCapture()` 调用时序至状态提交之后、取消边缘自动退出改用 `Alt + Drag`、扩大 `hit_rect`、增加 `last_down_pos` 防误退校验）。
4. **严重性能与 CPU 卡顿治理（刚完成并实测验证）**：
   - 解决 DirectComposition 交换链 `Present(1, 0)` 不阻塞导致的千帧空转、每帧数十次临时 GPU 渐变创建、`PushLayer` 全屏离屏合成及后台全盘重扫问题。
5. **最新提出的三项 Bug / 体验增强（待你接手实现）**：
   - 单击选中图标/图片后按 `Delete` 键直接删除（移入回收站）。
   - 当 Windows 有消息弹窗（Toast 通知、系统消息框等）且用户点击后，出现软件被压在其他界面下面的 Z-order / 焦点 Bug。
   - 最上方 Hero 区大图标向右拖动时无法移动到最右侧位置，而下方普通分类网格图标可以。

---

## 3. 已完成且已验证的当前进度

### A. 已完成的代码改动（全部已编译并通过验证）
1. **核心能力（v9 + v9.1）**：
   - `kori-core`：`AppState` 已支持 `auto_minimize_others`、`autostart_enforced`、`custom_order`、`hero_paths`、`stage_origin`；`vector_search.rs` 实现 128 维语义向量 + 预计算零分配检索。
   - `kori-shell`：实现窗口最小化/恢复、`Progman -> WorkerW` 动态壁纸兼容隐藏原生图标、通用右键菜单、Task Scheduler + Registry 自启与托盘菜单。
   - `kori-ui`：完成拖拽松手防退修复。
2. **性能优化全套改造**：
   - [motion.rs](file:///E:/Code/Kori/crates/kori-ui/src/motion.rs)：加入像素级收敛阈值 `Spring::new_px`（`pos_eps = 0.25`, `vel_eps = 1.0`），静止后立即结束动画休眠。
   - [d2d.rs](file:///E:/Code/Kori/crates/kori-ui/src/d2d.rs)：预烘焙并缓存 `shadow_bitmap`（64x64）、`bloom_bitmap`（96x96）、`haze_bitmap`（96x96）、`rule_bitmap`（256x2）；新增 `sync_theme_bitmaps` / `draw_shadow_ellipse` / `draw_tinted_glow` / `draw_cached_glow_rule` / `flush_vsync`；DirectWrite 文本/宽度/溢出缓存改用 FNV-1a `u64` 哈希键；`draw_text_optical_halo` 降为单偏移投影 + 前景文字。
   - [layout.rs](file:///E:/Code/Kori/crates/kori-ui/src/layout.rs) & [paint.rs](file:///E:/Code/Kori/crates/kori-ui/src/paint.rs)：`FloatItemLayout` 预计算 `display_name`；`PaintModel.item_poses` 改为复用切片 `&'a [AnimatedItemPose]`；移除 `paint_search_band` 全屏 `PushLayer`/`PopLayer`。
   - [app_window.rs](file:///E:/Code/Kori/crates/kori-ui/src/app_window.rs)：主动画循环引入 `DwmFlush` + `frame_start.elapsed() < 3ms -> sleep(12ms)` 节拍限流（兼容 RustDesk 远程桌面场景），动画期间跳过 `WM_PAINT` 冗余重绘。
   - [pc_search.rs](file:///E:/Code/Kori/crates/kori-shell/src/pc_search.rs)：后台盘符索引线程降至 `THREAD_PRIORITY_BELOW_NORMAL`，且当 `vector_index.kvec` 条目 `>= 1000` 且距上次更新不足 6 小时时跳过启动全盘重爬。

### B. 已实测数据（最近一次验证结果）
- `cargo test --workspace --offline`：9/9 测试通过（耗时 `0.35s`）。
- `cargo build --release --offline`：0 错误、0 警告（耗时 `7.17s`），已复制生成 [kori.exe](file:///E:/Code/Kori/target/release/kori.exe)。
- **真机 CPU 性能基准（`2512x1392` 窗口）**：
  - 启动 `1.5s`：`StartupCpuSec = 1.4375s`（优化前为 `29.89s`）
  - 连续执行 4 次 `Tab` 动画 + 视差鼠标扫掠 + 5 次顶部下拉拖拽后：`AfterAnimCpuSec = 1.4531s`（交互动画 CPU 增量仅 `0.0156s`）
  - 弹簧收敛静置 `2s` 增量：`IdleCpu2sDeltaSec = 0`（无后台空转）
- **端到端交互验证**：`InitialVisible=True`、`SweepDragAllStayedOpen=True`、`BlankHide=False`、`HotCornerShow=True`、`ToggleHide=False -> ToggleShow=True`、`CrashEventsSinceLaunch=0`。

---

## 4. 待办任务与根因定位（下一步需修复的 3 个 Bug）

> 以下 3 项代码**尚未修改**，已完成完整排查与方案设计，请直接实施并在真机验证后打包发布最终完整版。

### 任务 1：加入「单击选中 + `Delete` 键删除到回收站」

- **现状定位**：
  - [app_window.rs](file:///E:/Code/Kori/crates/kori-ui/src/app_window.rs#L2367-L2397)（`WM_LBUTTONDOWN`）单击 `HitTarget::Item(idx)` 已设置 `ctrl.selected_item = Some(idx)`，且 [paint.rs](file:///E:/Code/Kori/crates/kori-ui/src/paint.rs#L649-L660) 已会绘制 `is_sel` 选中框；[app_window.rs](file:///E:/Code/Kori/crates/kori-ui/src/app_window.rs#L2398-L2503)（`WM_LBUTTONUP`）不会触发单击启动。
  - [app_window.rs](file:///E:/Code/Kori/crates/kori-ui/src/app_window.rs#L2668-L2750)（`WM_KEYDOWN`）目前没有处理 `VK_DELETE`；[actions.rs](file:///E:/Code/Kori/crates/kori-shell/src/actions.rs) 中也没有删除/移入回收站函数。
  - **防误删注意**：[app_window.rs](file:///E:/Code/Kori/crates/kori-ui/src/app_window.rs#L2653-L2657)（`WM_CHAR`）打字搜索时会自动把 `selected_item` 设为 `Some(0)`。若不做区分，用户搜索时按 `Del` 可能误删第一条结果。
- **建议改动方案**：
  1. 在 [actions.rs](file:///E:/Code/Kori/crates/kori-shell/src/actions.rs) 新增 `pub fn move_to_recycle_bin(path: &Path) -> Result<(), String>`：使用 `SHFileOperationW`（`FO_DELETE`，`FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT`，`pFrom` 双 `\0` 结尾 UTF-16），静默移入 Windows 回收站（可恢复且不弹阻塞模态框）。
  2. 在 [pc_search.rs](file:///E:/Code/Kori/crates/kori-shell/src/pc_search.rs#L153-L170) 新增 `PcSearchIndex::remove_path(&self, path_key: &str)`，并在 `search()` 映射最终候选（最多 32 条）时过滤 `!e.path.exists()`，避免已删除的电脑搜索文件残留鬼影。
  3. 在 [app_window.rs](file:///E:/Code/Kori/crates/kori-ui/src/app_window.rs) 的 `Controller` 中增加 `explicit_selection: bool`：
     - 点击 `HitTarget::Item(idx)` 与方向键移动 `navigate_arrow` 时置 `true`；打字搜索自动选中 `Some(0)`、点击搜索框、切换筛选标签或选中置空时置 `false`。
     - 在 `WM_KEYDOWN` 中处理 `VK_DELETE`：若 `preview_item.is_some()` 或 `explicit_selection == true` 且存在 `selected_item`，调用 `move_to_recycle_bin(&item.path)`；成功后清理 `preview_item`、`app_state` 中的 `hero_paths` / `custom_order` / `desktop_visible_paths` / `pinned_paths` 并保存，`pc_index.remove_path(...)`，即时刷新 `reload_desktop()` 与 `rebuild_layout()`，并将 `selected_item` 顺延保持在相邻可用索引以便连续删除。
  4. 可选同步在 [desktop_stage.rs](file:///E:/Code/Kori/crates/kori-ui/src/desktop_stage.rs)（其 `StageState` 已有 `selected: Option<usize>`）支持点击获焦 + `VK_DELETE` 删除常驻图标并发送 `WM_APP_STAGE_SYNC`。

---

### 任务 2：修复「点击 Windows 消息弹窗时软件出现在界面下面」的 Z-order / 焦点 Bug

- **根因定位**：
  1. **强置顶遮挡**：[app_window.rs](file:///E:/Code/Kori/crates/kori-ui/src/app_window.rs#L327-L329) 创建窗口时使用了 `WS_EX_TOPMOST`，且 [app_window.rs](file:///E:/Code/Kori/crates/kori-ui/src/app_window.rs#L147) `WindowOp::Show` 调用了 `SetWindowPos(hwnd, HWND_TOPMOST, ...)`。只要 Kori 处于 `TOPMOST`，Windows 消息弹窗、系统对话框（如 `#32770` 属性/确认框）、或用户点击弹窗新打开的软件都会被压在 Kori 界面下面（尤其在退出淡出动画的 `~200ms` 窗口期以及右键打开原生菜单项时）。
  2. **失焦恢复误抢焦点（核心原因）**：当用户点击外部 Windows 消息弹窗时，[app_window.rs](file:///E:/Code/Kori/crates/kori-ui/src/app_window.rs#L2751-L2769)（`WM_ACTIVATE`，`!active`）调用了 `ctrl.hide_panel()`（传入的是 `RestoreMode::Dismissed`）。随后动画结束时，[window_manager.rs](file:///E:/Code/Kori/crates/kori-shell/src/window_manager.rs#L122-L157) 执行 `restore_minimized_windows(RestoreMode::Dismissed)`：
     - 使用 **`SW_RESTORE`** 恢复此前被 Kori 最小化的全部旧窗口（`SW_RESTORE` 会主动激活并拉升旧窗口的 Z-order）；
     - 且强行执行 **`SetForegroundWindow(prev_fg)`**，直接把点击弹窗前最小化的旧软件切回最前面，**将用户刚点击弹窗打开的目标软件或弹窗压到了界面下面！**
  3. **最小化扫描未跳过系统弹窗**：[window_manager.rs](file:///E:/Code/Kori/crates/kori-shell/src/window_manager.rs#L47-L63) 的 `IGNORED_CLASSES` 缺少 `"#32770"`（标准系统弹窗/属性页）、`"OperationStatusWindow"`、`"ToastNotification"`，且 `enum_minimize_proc` 未跳过 `WS_EX_TOPMOST` 悬浮窗。
- **建议改动方案**：
  1. 在 [app_window.rs](file:///E:/Code/Kori/crates/kori-ui/src/app_window.rs)：
     - `CreateWindowExW` 去掉 `WS_EX_TOPMOST`（保留 `WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP`）。
     - 在 `WindowOp::Show` 与首屏显示时，先短暂置顶提权再立即降为普通 Z-order 顶部：依次执行 `SetWindowPos(hwnd, HWND_TOPMOST, ...)` -> `ShowWindow(SW_SHOW)` -> `force_foreground(hwnd)` -> **`SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)`**。这样 Kori 仍在所有普通窗口之上，但绝不压住 Windows 消息弹窗/通知/系统框。
     - `WindowOp::Hide` 与打开右键原生菜单前也确保 `HWND_NOTOPMOST`。
     - **`WM_ACTIVATE` (`!active`)**：立即设 `HWND_NOTOPMOST`，并用 **`ctrl.hide_panel_with(RestoreMode::ForLaunch)`**（而不是 `Dismissed`！）隐藏面板，避免在用户点击外部消息弹窗后抢回旧焦点。
  2. 在 [window_manager.rs](file:///E:/Code/Kori/crates/kori-shell/src/window_manager.rs)：
     - `IGNORED_CLASSES` 加入 `"#32770"`、`"OperationStatusWindow"`、`"ToastNotification"`、`"Windows.UI.Input.InputSite.WindowClass"`；`enum_minimize_proc` 跳过 `(ex & WS_EX_TOPMOST.0) != 0` 的窗口。
     - `restore_minimized_windows(mode)`：
       - 先记录当前前台窗口 `let cur_fg = GetForegroundWindow();`。
       - 当 `mode == RestoreMode::ForLaunch` 时，使用 **`SW_SHOWNOACTIVATE`** 恢复此前被最小化的窗口，并通过 `SetWindowPos(hwnd, cur_fg, ..., SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)` 将旧窗口严格置于 `cur_fg` 下方；循环结束后若 `cur_fg` 有效且非桌面壳/Kori，再确保 `SetWindowPos(cur_fg, HWND_TOP, ..., SWP_NOACTIVATE)`。
       - 当 `mode == RestoreMode::Dismissed` 时，仅当 `cur_fg.0.is_null() || is_shell_or_kori(cur_fg)` 才调用 `SetForegroundWindow(prev_fg)`，绝不从已激活的第三方窗体/通知软件手中抢焦点。

---

### 任务 3：修复「最上面最大图标（Hero 区）右拖动不到最右边」

- **根因定位**：
  - 查看 [layout.rs](file:///E:/Code/Kori/crates/kori-ui/src/layout.rs#L183-L185) 与 [app_window.rs](file:///E:/Code/Kori/crates/kori-ui/src/app_window.rs#L1443-L1455)：
    - Hero 大图标尺寸为 `hero_icon = 96.0 * s`，格子宽度 `hero_cell = 156.0 * s`，间距 `hero_gap = 18.0 * s`，相邻中心距高达 `174.0 px`。
    - 但 `handle_reorder_move` 第 1450 行使用了硬编码圆形半径判定：
      `let threshold = if it.is_hero { 92.0 } else { 58.0 };`
      配合第 1407 行的 `last_swap.elapsed() >= 120ms` 节流：当用户快速向右拖到最右侧图标外半区（`x > last_hero.cx + 65` 或鼠标沿图标下半部文字区滑动导致纵向 `|y - cy| ≈ 65..75` 时），欧氏距离 `hypot(dx, dy) > 92.0`，`best_target` 直接变为 `None`，于是大图标只能换到倒数第二个位置（索引 6），**永远无法交换到最右侧槽位（索引 7）**！
    - 同时 [app_window.rs](file:///E:/Code/Kori/crates/kori-ui/src/app_window.rs#L1410) 在拖拽期间对 `y < self.layout.hero_zone_bottom` 无纵向滞后容差（hysteresis），拖到最右端手腕微往下偏就会立刻被判定离开 Hero 区（执行 `set_hero_pinned(..., false)` 掉入下方 `工具` 栏）。
- **建议改动方案**：
  1. 在 [app_window.rs](file:///E:/Code/Kori/crates/kori-ui/src/app_window.rs#L1389-L1530) 的 `handle_reorder_move` 中：
     - 若当前拖拽源本身处于 Hero 区（`is_hero`）且在 `FloatFilter::All`、无搜索词状态下，给 `hero_zone_bottom` 增加约 `+14.0` px 的纵向迟滞，防止水平右拖时轻微下偏误脱出 Hero。
     - 当 `target_in_hero && self.filter == FloatFilter::All && self.query.trim().is_empty()` 时，不再用半径 `92.0` 的圆去碰 Hero 中心点，而是**按横向 X 区间直接映射整条 Hero 横排**：
       - 取 `self.layout.items` 中所有 `it.is_hero` 项（本身已按从左到右排列）；
       - 若 `x >= last_hero.cx`，目标槽位直接锁定为 `last_hero`（若 `last_hero` 已是 `drag_key`，则不回跳保持在最右）；
       - 若 `x <= first_hero.cx`，目标槽位直接锁定为 `first_hero`；
       - 否则取 `(it.cx - x).abs()` 最近的 Hero 项；当选定目标与 `drag_key` 不同时赋值给 `best_target`。
  2. 顺便检查 `seed_hero_paths_from_layout()` / `rebuild_layout()`（`lines 803-868`），避免已不存在于桌面的失效路径占满 `hero_paths` 前 8 个槽位导致排序截断。

---

## 5. 编译、验证与发布运行指引（避坑指南）

1. **PowerShell 5.1 语法注意**：
   - 不要使用 `&&` / `||`，改用 `;` 和 `$LASTEXITCODE -eq 0`。
   - C# `Add-Type` 内联脚本请用单引号 `@' ... '@` 避免 `$""` 被 PowerShell 插值破坏。
2. **离线构建与正式版产物同步（必做）**：
   ```powershell
   Get-Process kori -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
   Set-Location E:\Code\Kori
   cargo test --workspace --offline
   if ($LASTEXITCODE -eq 0) {
       cargo build --release --offline
       if ($LASTEXITCODE -eq 0) {
           Copy-Item "D:\DevCache\cargo-target\release\kori.exe" "E:\Code\Kori\target\release\kori.exe" -Force
       }
   }
   ```
3. **E2E 自动化验证参考消息常量**（见 `crates/kori-shell/src/lib.rs` 与 `app_window.rs`）：
   - 主窗口类名：`KoriDesktopWindow`，桌面常驻小窗类名：`KoriDesktopStage`。
   - 切换显示隐藏消息：`WM_APP_TOGGLE_PANEL = 0x8001` 或 `WM_HOTKEY (0x0312)` 且 `wParam = HOTKEY_ID (100)`；热角唤出消息：`WM_APP_HOTCORNER = 0x8007`。
   - 重点新增实测用例：
     - **单击 + `VK_DELETE` 测试**：对临时测试文件模拟 `WM_LBUTTONDOWN`/`WM_LBUTTONUP` 后发送 `WM_KEYDOWN VK_DELETE (0x2E)`，确认测试文件消失且 UI 无崩溃（测试文件可用临时图片置于桌面后确认进入回收站或自动清理）。
     - **弹窗 Z-order 测试**：在 Kori 显示状态下检查 `KoriDesktopWindow` 的 `GWL_EXSTYLE` 不含 `WS_EX_TOPMOST (0x8)`；弹出一个测试窗口或触发失焦后，确认外部窗口保持在前景顶部不被旧窗口或 Kori 遮挡。
     - **Hero 最右拖拽测试**：从最左侧 Hero 图标中心按下并拖拽至最右侧 Hero 图标右侧（如 `last_hero.cx + 120`），松手后验证最左侧图标已持久交换到 Hero 最后一个槽位且窗口保持开启。
4. **独立守护模式拉起正式版**（注意不要用 `explorer.exe` 直接拉起带参命令，它会剥离命令行参数）：
   ```powershell
   Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{
       CommandLine = '"E:\Code\Kori\target\release\kori.exe" --guardian --show-first'
   }
   ```
   拉起后确认存在 `--guardian --show-first` 与 `--managed` 两个 `kori.exe` 进程且 `Responding = $true`、静置 `2s` CPU 增量 `< 0.05s`、`wallpaper64` 动态壁纸正常存活。
