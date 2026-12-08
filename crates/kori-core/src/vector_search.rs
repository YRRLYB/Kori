use crate::search::{pinyin_initials, search_score, search_score_precomputed};

pub const VEC_DIM: usize = 128;
pub type Vec128 = [i8; VEC_DIM];

const SUBSPACE_A: usize = 64;
const SUBSPACE_B: usize = 64;

struct ConceptAxis {
    primary: usize,
    secondary: usize,
    group_axis: usize,
    sub_keywords: &'static [&'static str],
    word_keywords: &'static [&'static str],
    exts: &'static [&'static str],
}

const CONCEPTS: &[ConceptAxis] = &[
    // 0: Code / IDE / Dev
    ConceptAxis {
        primary: 0,
        secondary: 18,
        group_axis: 36,
        sub_keywords: &[
            "代码", "编程", "开发", "编辑器", "编译器", "终端", "脚本", "调试",
            "vscode", "visual studio", "cursor", "intellij", "pycharm", "webstorm",
            "clion", "goland", "android studio", "eclipse", "neovim", "sublime",
            "github", "gitlab", "powershell", "windowsterminal", "cargo", "nodejs",
            "python", "typescript", "javascript", "rust", "docker", "kubernetes",
        ],
        word_keywords: &[
            "code", "ide", "dev", "git", "cmd", "wt", "vim", "nvim", "py", "js", "ts",
            "cpp", "java", "go", "sdk", "jdk", "cli", "ssh", "api", "repo", "src",
        ],
        exts: &[
            "rs", "py", "js", "ts", "tsx", "jsx", "c", "cpp", "h", "hpp", "java", "go",
            "cs", "sln", "csproj", "toml", "yaml", "yml", "sh", "ps1", "bat",
        ],
    },
    // 1: Browser / Web
    ConceptAxis {
        primary: 1,
        secondary: 19,
        group_axis: 37,
        sub_keywords: &[
            "浏览器", "上网", "网页", "书签", "收藏夹", "主页",
            "chrome", "microsoft edge", "firefox", "brave", "opera", "vivaldi",
            "safari", "centbrowser", "360极速", "夸克浏览器",
        ],
        word_keywords: &["browser", "web", "edge", "arc", "url", "http", "https"],
        exts: &["html", "htm", "url", "mhtml"],
    },
    // 2: Chat / Social / IM
    ConceptAxis {
        primary: 2,
        secondary: 20,
        group_axis: 38,
        sub_keywords: &[
            "聊天", "社交", "沟通", "通讯", "私信", "客服", "邮箱", "邮件",
            "微信", "wechat", "weixin", "企业微信", "钉钉", "dingtalk", "飞书",
            "feishu", "lark", "discord", "telegram", "whatsapp", "slack", "outlook",
            "thunderbird", "foxmail",
        ],
        word_keywords: &["chat", "im", "qq", "tim", "mail", "email"],
        exts: &["eml", "msg"],
    },
    // 3: Office Docs / Notes
    ConceptAxis {
        primary: 3,
        secondary: 21,
        group_axis: 39,
        sub_keywords: &[
            "文档", "办公", "写作", "合同", "简历", "方案", "报告", "论文",
            "笔记", "备忘", "说明书", "手册", "纪要", "协议", "word", "winword",
            "wps文字", "notion", "obsidian", "typora", "logseq", "evernote",
            "印象笔记", "有道云笔记", "onenote", "acrobat", "foxit", "阅读器",
        ],
        word_keywords: &["doc", "docs", "note", "notes", "memo", "pdf", "wps", "writer", "md"],
        exts: &["doc", "docx", "pdf", "md", "txt", "rtf", "odt"],
    },
    // 4: Spreadsheets / Finance / Data
    ConceptAxis {
        primary: 4,
        secondary: 22,
        group_axis: 39,
        sub_keywords: &[
            "表格", "财务", "发票", "账单", "预算", "报销", "统计", "报表",
            "核算", "工资", "营收", "税", "账本", "数据库", "excel", "wps表格",
            "sqlite", "dbeaver", "navicat", "mysql", "postgres",
        ],
        word_keywords: &["sheet", "sheets", "xls", "xlsx", "csv", "sql", "db", "data", "tax"],
        exts: &["xlsx", "xls", "csv", "tsv", "db", "sqlite", "sql"],
    },
    // 5: Slides / Presentations
    ConceptAxis {
        primary: 5,
        secondary: 23,
        group_axis: 39,
        sub_keywords: &[
            "演示", "幻灯片", "汇报", "演讲", "答辩", "路演", "课件",
            "powerpoint", "keynote", "wps演示", "slides",
        ],
        word_keywords: &["ppt", "pptx", "slide", "deck"],
        exts: &["ppt", "pptx", "odp"],
    },
    // 6: Image / Photo / Design / 3D
    ConceptAxis {
        primary: 6,
        secondary: 24,
        group_axis: 40,
        sub_keywords: &[
            "图片", "照片", "修图", "p图", "美图", "抠图", "设计", "海报",
            "截图", "画图", "绘", "插画", "素材", "相机", "相册", "平面", "建模",
            "photoshop", "lightroom", "illustrator", "figma", "canva", "sketch",
            "krita", "gimp", "pixpin", "snipaste", "sharex", "blender", "cinema4d",
            "autocad", "美图秀秀", "醒图", "可画",
        ],
        word_keywords: &["ps", "psd", "ai", "3d", "cad", "img", "image", "photo", "pic", "png", "jpg"],
        exts: &[
            "png", "jpg", "jpeg", "webp", "bmp", "gif", "psd", "svg", "ai", "ico",
            "tif", "tiff", "raw", "heic", "blend", "dwg",
        ],
    },
    // 7: Video / Film / Editing / Screen Record
    ConceptAxis {
        primary: 7,
        secondary: 25,
        group_axis: 40,
        sub_keywords: &[
            "视频", "电影", "影视", "剪辑", "录屏", "直播", "动画", "番剧",
            "哔哩哔哩", "bilibili", "youtube", "爱奇艺", "腾讯视频", "优酷",
            "premiere", "after effects", "davinci", "resolve", "剪映", "capcut",
            "potplayer", "vlc", "mpv", "iina", "obs", "bandicam", "ffmpeg",
        ],
        word_keywords: &["video", "movie", "film", "clip", "pr", "ae", "rec", "mp4", "mkv"],
        exts: &["mp4", "mkv", "mov", "avi", "wmv", "flv", "webm", "m4v", "prproj", "aep"],
    },
    // 8: Audio / Music
    ConceptAxis {
        primary: 8,
        secondary: 26,
        group_axis: 40,
        sub_keywords: &[
            "音乐", "音频", "听歌", "歌曲", "歌单", "歌词", "录音", "声卡", "播客",
            "网易云音乐", "cloudmusic", "qq音乐", "酷狗", "酷我", "汽水音乐",
            "spotify", "apple music", "foobar", "audition", "audacity", "fl studio",
        ],
        word_keywords: &["music", "audio", "song", "sound", "mp3", "flac", "wav", "daw"],
        exts: &["mp3", "flac", "wav", "aac", "ogg", "m4a", "wma"],
    },
    // 9: Games / Launchers
    ConceptAxis {
        primary: 9,
        secondary: 27,
        group_axis: 41,
        sub_keywords: &[
            "游戏", "娱乐", "游玩", "联机", "启动器", "加速器",
            "steam", "epic games", "wegame", "battlenet", "战网", "ea desktop",
            "eadesktop", "ubisoft", "gog galaxy", "riot", "xbox", "uu加速器",
            "原神", "yuanshen", "genshin", "星穹铁道", "star rail", "绝区零",
            "zenless", "英雄联盟", "league of legends", "无畏契约", "valorant",
            "反恐精英", "counter-strike", "minecraft", "黑神话", "悟空", "wukong",
            "赛博朋克", "cyberpunk", "elden ring", "艾尔登", "王者荣耀",
        ],
        word_keywords: &["game", "games", "lol", "cs", "cs2", "csgo", "rpg", "fps", "play"],
        exts: &["uproject", "gba", "nds", "nsp", "xci", "rom"],
    },
    // 10: Archives / Installers / Packages
    ConceptAxis {
        primary: 10,
        secondary: 28,
        group_axis: 42,
        sub_keywords: &[
            "压缩", "解压", "打包", "归档", "安装包", "安装程序", "镜像", "固件",
            "7-zip", "7z", "winrar", "bandizip", "setup", "installer", "portable",
        ],
        word_keywords: &["zip", "rar", "tar", "iso", "msi", "pkg", "dmg", "apk", "exe"],
        exts: &["zip", "rar", "7z", "tar", "gz", "bz2", "xz", "iso", "msi", "cab"],
    },
    // 11: Proxy / VPN / Remote Desktop / Network
    ConceptAxis {
        primary: 11,
        secondary: 29,
        group_axis: 43,
        sub_keywords: &[
            "代理", "梯子", "节点", "科学上网", "翻墙", "机场", "分流", "网络",
            "远程", "远控", "投屏", "内网", "传输", "clash", "clash verge",
            "v2ray", "mihomo", "singbox", "nekoray", "shadowsocks", "wireguard",
            "tailscale", "zerotier", "rustdesk", "todesk", "向日葵", "sunlogin",
            "anydesk", "teamviewer", "parsec", "moonlight", "wireshark", "fiddler",
        ],
        word_keywords: &["vpn", "proxy", "node", "ftp", "sftp", "rdp", "vnc", "lan", "net"],
        exts: &["ovpn", "rdp"],
    },
    // 12: System / Utilities / Hardware / Drivers
    ConceptAxis {
        primary: 12,
        secondary: 30,
        group_axis: 42,
        sub_keywords: &[
            "系统", "控制面板", "任务管理器", "注册表", "设备管理器", "命令行",
            "驱动", "显卡", "处理器", "硬件", "清理", "卸载", "优化", "跑分",
            "工具箱", "计算器", "日历", "时钟", "记事本", "资源管理器", "回收站",
            "nvidia", "geforce", "amd", "intel", "cpu-z", "gpu-z", "aida64",
            "hwinfo", "crystaldisk", "dism", "geek uninstaller", "geek", "everything",
            "powertoys", "autohotkey", "control panel", "settings", "taskmgr",
        ],
        word_keywords: &["sys", "system", "gpu", "cpu", "bios", "reg", "util", "clean"],
        exts: &["sys", "inf", "reg", "msc", "cpl", "dll"],
    },
    // 13: Cloud / Sync / Downloads
    ConceptAxis {
        primary: 13,
        secondary: 31,
        group_axis: 43,
        sub_keywords: &[
            "网盘", "云盘", "云端", "同步", "备份", "下载", "磁力", "种子",
            "百度网盘", "baidunetdisk", "夸克", "quark", "阿里云盘", "aliyun",
            "115", "pikpak", "onedrive", "dropbox", "google drive", "icloud",
            "迅雷", "thunder", "qbittorrent", "utorrent", "bitcomet", "motrix",
            "ndm", "internet download", "downloads",
        ],
        word_keywords: &["cloud", "sync", "drive", "idm", "aria2", "bt", "dl"],
        exts: &["torrent"],
    },
    // 14: AI / LLM / Models
    ConceptAxis {
        primary: 14,
        secondary: 32,
        group_axis: 36,
        sub_keywords: &[
            "人工智能", "大模型", "模型", "生图", "炼丹", "对话", "智能体",
            "gemini", "chatgpt", "openai", "claude", "anthropic", "deepseek",
            "grok", "ollama", "lm studio", "comfyui", "stable diffusion",
            "pytorch", "tensorflow", "huggingface", "copilot", "antigravity",
        ],
        word_keywords: &["ai", "llm", "gpt", "agi", "ml", "lora", "ckpt", "onnx", "mcp"],
        exts: &["onnx", "safetensors", "pt", "pth", "gguf"],
    },
    // 15: Study / Books / Translation
    ConceptAxis {
        primary: 15,
        secondary: 33,
        group_axis: 37,
        sub_keywords: &[
            "学习", "作业", "课程", "考试", "复习", "教材", "课本", "电子书",
            "题库", "资料", "参考", "论文", "翻译", "词典", "词汇", "英语",
            "日语", "anki", "zotero", "calibre", "kindle", "deepl", "有道",
            "欧路词典", "pot", "bob",
        ],
        word_keywords: &["study", "book", "ebook", "edu", "dict", "trans", "paper", "quiz"],
        exts: &["epub", "mobi", "azw3", "djvu", "caj"],
    },
    // 16: Work / Meetings / Projects / Productivity
    ConceptAxis {
        primary: 16,
        secondary: 34,
        group_axis: 38,
        sub_keywords: &[
            "工作", "项目", "计划", "日程", "待办", "任务", "总结", "周报",
            "日报", "年终", "会议", "腾讯会议", "wemeet", "teams", "webex",
            "jira", "trello", "linear", "todo", "ticktick", "滴答清单",
            "project", "workspace",
        ],
        word_keywords: &["work", "meet", "meeting", "zoom", "plan", "task", "pm", "okr"],
        exts: &[],
    },
    // 17: Wallpaper / Desktop / Customization / Fonts
    ConceptAxis {
        primary: 17,
        secondary: 35,
        group_axis: 40,
        sub_keywords: &[
            "壁纸", "动态壁纸", "桌面", "主题", "美化", "透明", "皮肤", "字体",
            "wallpaper", "wallpaper engine", "wallpaper64", "wallpaper32", "lively",
            "rainmeter", "translucenttb", "startallback", "explorerpatcher", "kori",
        ],
        word_keywords: &["theme", "font", "fonts", "icon", "icons", "ui", "desk"],
        exts: &["ttf", "otf", "woff", "woff2", "theme", "msstyles"],
    },
];

/// Encodes a desktop item or file into a pre-computed 128-dimensional int8 embedding.
pub fn embed_document(
    name: &str,
    ext: &str,
    parent_hint: &str,
    is_dir: bool,
    snippet: &str,
) -> Vec128 {
    let mut full_text = String::with_capacity(name.len() + parent_hint.len() + snippet.len() + 16);
    full_text.push_str(name);
    if !ext.is_empty() {
        full_text.push('.');
        full_text.push_str(ext);
    }
    if !parent_hint.is_empty() {
        full_text.push(' ');
        full_text.push_str(parent_hint);
    }
    if !snippet.is_empty() {
        full_text.push(' ');
        full_text.push_str(snippet);
    }

    let mut sub_a = [0.0f32; SUBSPACE_A];
    activate_concepts(&full_text, ext, is_dir, &mut sub_a);

    let mut sub_b = [0.0f32; SUBSPACE_B];
    project_text_features(name, 3.0, &mut sub_b);
    let py = pinyin_initials(name);
    if !py.is_empty() {
        project_ascii_token(&py, 1.8, &mut sub_b);
    }
    if !ext.is_empty() {
        let ext_tok = format!(".{}", ext.to_ascii_lowercase());
        project_ascii_token(&ext_tok, 1.7, &mut sub_b);
    }
    if !parent_hint.is_empty() {
        project_text_features(parent_hint, 1.1, &mut sub_b);
    }
    if !snippet.is_empty() {
        project_text_features(snippet, 0.75, &mut sub_b);
    }

    finalize_vec(&sub_a, &sub_b)
}

/// Encodes a user search query into a 128-dimensional int8 embedding compatible with `embed_document`.
pub fn embed_query(query: &str) -> Vec128 {
    let q = query.trim();
    if q.is_empty() {
        return [0i8; VEC_DIM];
    }

    let mut sub_a = [0.0f32; SUBSPACE_A];
    let guessed_ext = q.trim_start_matches('.').to_ascii_lowercase();
    activate_concepts(q, &guessed_ext, false, &mut sub_a);

    let mut sub_b = [0.0f32; SUBSPACE_B];
    project_text_features(q, 3.0, &mut sub_b);
    let py = pinyin_initials(q);
    if !py.is_empty() {
        project_ascii_token(&py, 1.8, &mut sub_b);
    }

    finalize_vec(&sub_a, &sub_b)
}

/// Computes cosine similarity in [-1.0, 1.0] between two L2-normalized int8 embeddings.
#[inline]
pub fn cosine_sim_i8(a: &Vec128, b: &Vec128) -> f32 {
    let mut dot: i32 = 0;
    let mut na: i32 = 0;
    let mut nb: i32 = 0;
    for i in 0..VEC_DIM {
        let av = a[i] as i32;
        let bv = b[i] as i32;
        dot += av * bv;
        na += av * av;
        nb += bv * bv;
    }
    if na == 0 || nb == 0 {
        return 0.0;
    }
    dot as f32 / ((na as f32).sqrt() * (nb as f32).sqrt())
}

/// Fast normalized dot product between two pre-normalized L2 `Vec128` embeddings (`norm ≈ 127`).
#[inline]
pub fn dot_norm_i8(a: &Vec128, b: &Vec128) -> f32 {
    let mut dot: i32 = 0;
    for i in 0..VEC_DIM {
        dot += (a[i] as i32) * (b[i] as i32);
    }
    dot as f32 / (127.0 * 127.0)
}

/// Scores `(name_lower, ext_lower, pinyin, doc_vec)` against `(q_lower, query_vec)` with ZERO heap allocations.
#[inline]
pub fn hybrid_search_score_precomputed(
    name_lower: &str,
    ext_lower: &str,
    pinyin: &str,
    doc_vec: &Vec128,
    q_lower: &str,
    query_vec: &Vec128,
) -> Option<i32> {
    let sim = dot_norm_i8(doc_vec, query_vec);
    if let Some(lex) = search_score_precomputed(name_lower, ext_lower, pinyin, q_lower) {
        let sem_boost = if sim > 0.0 {
            (sim * 240.0) as i32
        } else {
            0
        };
        return Some(lex + sem_boost);
    }
    if sim >= 0.34 {
        Some((sim * 520.0) as i32)
    } else {
        None
    }
}

/// Scores `(name, ext, doc_vec)` against `(query, query_vec)` by fusing lexical/pinyin precision
/// with 128-dim semantic vector similarity.
pub fn hybrid_search_score(
    name: &str,
    ext: &str,
    doc_vec: &Vec128,
    query: &str,
    query_vec: &Vec128,
) -> Option<i32> {
    let sim = cosine_sim_i8(doc_vec, query_vec);
    if let Some(lex) = search_score(name, ext, query) {
        let sem_boost = if sim > 0.0 {
            (sim * 240.0) as i32
        } else {
            0
        };
        return Some(lex + sem_boost);
    }

    if sim >= 0.34 {
        Some((sim * 520.0) as i32)
    } else {
        None
    }
}

fn activate_concepts(text: &str, ext: &str, is_dir: bool, out: &mut [f32; SUBSPACE_A]) {
    let lower = text.to_ascii_lowercase();
    let ext_lower = ext.to_ascii_lowercase();
    let words = extract_ascii_words(&lower);

    for axis in CONCEPTS {
        let mut hit = 0.0f32;

        if !ext_lower.is_empty() && axis.exts.iter().any(|&e| e == ext_lower) {
            hit += 1.0;
        }
        for &kw in axis.sub_keywords {
            if lower.contains(kw) {
                hit += 1.0;
                break;
            }
        }
        for &wk in axis.word_keywords {
            if words.iter().any(|w| w == wk) {
                hit += 0.9;
                break;
            }
        }

        if hit > 0.0 {
            let amp = hit.clamp(0.8, 2.0);
            out[axis.primary] += amp;
            out[axis.secondary] += amp * 0.65;
            out[axis.group_axis] += amp * 0.45;
        }
    }

    if is_dir && lower.contains("folder") {
        out[44] += 0.4;
    }
}

fn extract_ascii_words(lower: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    for ch in lower.chars() {
        if ch.is_ascii_alphanumeric() {
            cur.push(ch);
        } else if !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

fn project_text_features(text: &str, weight: f32, out: &mut [f32; SUBSPACE_B]) {
    let lower = text.to_ascii_lowercase();

    // 1. ASCII whole words & character trigrams
    for word in extract_ascii_words(&lower) {
        project_ascii_token(&word, weight, out);
        let bytes = word.as_bytes();
        if bytes.len() >= 3 {
            for win in bytes.windows(3) {
                if let Ok(tri) = std::str::from_utf8(win) {
                    project_hash(fnv1a_bytes(tri.as_bytes()), weight * 0.42, out);
                }
            }
        }
    }

    // 2. CJK character unigrams and bigrams
    let cjk: Vec<char> = lower
        .chars()
        .filter(|c| ('\u{4E00}'..='\u{9FFF}').contains(c))
        .collect();
    for &ch in &cjk {
        let h = fnv1a_u32(ch as u32);
        project_hash(h, weight * 0.9, out);
    }
    for pair in cjk.windows(2) {
        let h = fnv1a_u64(((pair[0] as u64) << 32) | (pair[1] as u64));
        project_hash(h, weight * 1.15, out);
    }
}

fn project_ascii_token(tok: &str, weight: f32, out: &mut [f32; SUBSPACE_B]) {
    if !tok.is_empty() {
        project_hash(fnv1a_bytes(tok.as_bytes()), weight, out);
    }
}

fn project_hash(mut h: u64, weight: f32, out: &mut [f32; SUBSPACE_B]) {
    for _ in 0..3 {
        h = splitmix64(h.wrapping_add(0x9E37_79B9_7F4A_7C15));
        let idx = (h as usize) % SUBSPACE_B;
        let sign = if ((h >> 63) & 1) == 0 { 1.0 } else { -1.0 };
        out[idx] += sign * weight;
    }
}

fn finalize_vec(sub_a: &[f32; SUBSPACE_A], sub_b: &[f32; SUBSPACE_B]) -> Vec128 {
    let mut combined = [0.0f32; VEC_DIM];

    let norm_a: f32 = sub_a.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm_a > 1e-6 {
        let scale_a = 1.35 / norm_a;
        for i in 0..SUBSPACE_A {
            combined[i] = sub_a[i] * scale_a;
        }
    }

    let norm_b: f32 = sub_b.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm_b > 1e-6 {
        let scale_b = 0.75 / norm_b;
        for i in 0..SUBSPACE_B {
            combined[SUBSPACE_A + i] = sub_b[i] * scale_b;
        }
    }

    let total_norm: f32 = combined.iter().map(|v| v * v).sum::<f32>().sqrt();
    let mut out = [0i8; VEC_DIM];
    if total_norm > 1e-6 {
        for (i, &val) in combined.iter().enumerate() {
            let q = ((val / total_norm) * 127.0).round().clamp(-127.0, 127.0);
            out[i] = q as i8;
        }
    }
    out
}

#[inline]
fn fnv1a_bytes(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

#[inline]
fn fnv1a_u32(v: u32) -> u64 {
    fnv1a_bytes(&v.to_le_bytes())
}

#[inline]
fn fnv1a_u64(v: u64) -> u64 {
    fnv1a_bytes(&v.to_le_bytes())
}

#[inline]
fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}
