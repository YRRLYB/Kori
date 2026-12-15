<div align="center">
  <img src="assets/logo.svg" alt="Kori Logo" width="96" height="96" />
  <h1>Kori</h1>
  <p>直接浮现于壁纸之上的原生 Windows 桌面整理与极速启动器</p>
  <p>
    <a href="https://github.com/YRRLYB/Kori">GitHub · YRRLYB/Kori</a>
  </p>
</div>

---

纯 Rust + Win32 + DirectComposition 打造的轻量级 Windows 桌面工具——无模糊幕布、无外框遮挡，唤醒时图标直接以涟漪波浪动效浮现在你的真实壁纸上。

## 核心特点

- **零幕布真壁纸体验**：不清糊、不盖灰罩，实时提取壁纸亮度与色彩微调文字光学投影与高亮，兼容动态壁纸。
- **精致 120/144Hz 物理动效**：基于 `SwapChain::Present(1, 0)` VSync 锁帧同步与 DirectWrite 排版缓存；支持从触发原点扩散的有机波浪入场、跨图标丝滑滑行的焦点光环、以及打字自动舒展的搜索胶囊。
- **桌面 + 全电脑即时搜索**：后台低优先级广度索引开始菜单与全部本地固定盘（`C:\`, `D:\`, `E:\`, `F:\`…），直接打字即可同时搜桌面图标与全电脑应用/文件（支持中文拼音首字母）。
- **桌面上精选常驻几个图标**：虽然默认隐藏原生杂乱桌面图标，但你可以右键任意桌面文件选择 **「在桌面上常驻显示」**，只让那几个常用图标干净地留在真实桌面上（支持双击打开、拖拽与原生右键菜单）。

## 操作方式

- **唤出 / 收起**：轻触 **屏幕热角（默认左上角）** 或按 **`Alt + Space`**；点击空白壁纸或按 `Esc` 消散。
- **浏览与整理**：**单击选中**、**双击（或 `Enter`）打开**、按住拖出面板可直接丢进微信/浏览器、`Space` 快速预览、右键原生 Windows Shell 菜单（含「在桌面上常驻显示」「置顶到常用」）。

## 构建与测试

```powershell
cargo test --workspace --offline
cargo build --release --offline
```

---

<p align="center">
  <img src="signature.svg" alt="Yrrlyb Signature" width="200">
</p>
