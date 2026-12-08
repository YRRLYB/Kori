pub fn matches_query(name: &str, ext: &str, query: &str) -> bool {
    search_score(name, ext, query).is_some()
}

/// Scores how well `(name, ext)` matches `query`. Higher is better.
/// Supports case-insensitive substring, fuzzy subsequence, and Chinese Pinyin initials.
pub fn search_score(name: &str, ext: &str, query: &str) -> Option<i32> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Some(0);
    }

    let name_lower = name.to_ascii_lowercase();
    let full = if ext.is_empty() {
        name_lower.clone()
    } else {
        format!("{name_lower}.{}", ext.to_ascii_lowercase())
    };

    if name_lower == q || full == q {
        return Some(1000);
    }
    if name_lower.starts_with(&q) {
        return Some(850 - (name_lower.len() as i32).min(200));
    }
    if let Some(pos) = name_lower.find(&q) {
        return Some(700 - (pos as i32 * 4).min(200));
    }
    if let Some(pos) = full.find(&q) {
        return Some(620 - (pos as i32 * 4).min(200));
    }

    // Pinyin initial matching (ASCII letters against CJK characters + ASCII initials)
    let initials = pinyin_initials(name);
    if !initials.is_empty() {
        if initials.starts_with(&q) {
            return Some(560);
        }
        if initials.contains(&q) {
            return Some(480);
        }
        if let Some(gap) = subsequence_gap(&initials, &q) {
            return Some(400 - gap.min(180));
        }
    }

    // Fuzzy character subsequence match on full name
    subsequence_gap(&full, &q).map(|gap| 300 - gap.min(180))
}

/// Zero-allocation lexical + pinyin scoring using pre-lowercased fields and pre-extracted pinyin initials.
#[inline]
pub fn search_score_precomputed(
    name_lower: &str,
    ext_lower: &str,
    pinyin: &str,
    q_lower: &str,
) -> Option<i32> {
    if q_lower.is_empty() {
        return Some(0);
    }
    if name_lower == q_lower {
        return Some(1000);
    }
    if name_lower.starts_with(q_lower) {
        return Some(850 - (name_lower.len() as i32).min(200));
    }
    if let Some(pos) = name_lower.find(q_lower) {
        return Some(700 - (pos as i32 * 4).min(200));
    }
    if !ext_lower.is_empty() {
        if ext_lower == q_lower {
            return Some(640);
        }
        if ext_lower.contains(q_lower) {
            return Some(590);
        }
    }
    if !pinyin.is_empty() {
        if pinyin.starts_with(q_lower) {
            return Some(560);
        }
        if pinyin.contains(q_lower) {
            return Some(480);
        }
        if let Some(gap) = subsequence_gap(pinyin, q_lower) {
            return Some(400 - gap.min(180));
        }
    }
    subsequence_gap(name_lower, q_lower).map(|gap| 300 - gap.min(180))
}

fn subsequence_gap(haystack: &str, needle: &str) -> Option<i32> {
    let mut h_chars = haystack.chars().enumerate();
    let mut first_idx = None;
    let mut last_idx = 0usize;

    for nc in needle.chars() {
        let mut found = false;
        for (idx, hc) in h_chars.by_ref() {
            if hc == nc {
                if first_idx.is_none() {
                    first_idx = Some(idx);
                }
                last_idx = idx;
                found = true;
                break;
            }
        }
        if !found {
            return None;
        }
    }

    let span = last_idx.saturating_sub(first_idx.unwrap_or(0)) as i32;
    Some(span)
}

/// Extracts Pinyin initials for CJK characters and keeps ASCII alphanumerics lowercase.
pub fn pinyin_initials(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if let Some(py) = cjk_initial(ch) {
            out.push(py);
        }
    }
    out
}

/// Lookup table for common desktop/file/app Chinese characters + Unicode block heuristics
/// for frequent simplified Chinese terms so searching like `wx`, `zm`, `wj`, `tp`, `rj` works instantly.
fn cjk_initial(ch: char) -> Option<char> {
    // Explicit high-frequency dictionary for common desktop, app, document, and UI terms
    const TABLE: &[(char, char)] = &[
        ('微', 'w'), ('信', 'x'), ('支', 'z'), ('付', 'f'), ('宝', 'b'),
        ('钉', 'd'), ('飞', 'f'), ('书', 's'), ('企', 'q'), ('业', 'y'),
        ('腾', 't'), ('讯', 'x'), ('会', 'h'), ('议', 'y'), ('网', 'w'),
        ('易', 'y'), ('云', 'y'), ('音', 'y'), ('乐', 'l'), ('酷', 'k'),
        ('狗', 'g'), ('哔', 'b'), ('哩', 'l'), ('抖', 'd'), ('百', 'b'),
        ('度', 'd'), ('盘', 'p'), ('阿', 'a'), ('夸', 'k'), ('克', 'k'),
        ('迅', 'x'), ('雷', 'l'), ('浏', 'l'), ('览', 'l'), ('器', 'q'),
        ('谷', 'g'), ('歌', 'g'), ('火', 'h'), ('狐', 'h'), ('必', 'b'),
        ('应', 'y'), ('微', 'w'), ('软', 'r'), ('桌', 'z'), ('面', 'm'),
        ('文', 'w'), ('件', 'j'), ('夹', 'j'), ('档', 'd'), ('图', 't'),
        ('片', 'p'), ('照', 'z'), ('截', 'j'), ('屏', 'p'), ('录', 'l'),
        ('视', 's'), ('频', 'p'), ('剪', 'j'), ('映', 'y'), ('压', 'y'),
        ('缩', 's'), ('包', 'b'), ('安', 'a'), ('装', 'z'), ('程', 'c'),
        ('序', 'x'), ('工', 'g'), ('具', 'j'), ('箱', 'x'), ('设', 's'),
        ('置', 'z'), ('项', 'x'), ('目', 'm'), ('代', 'd'), ('码', 'm'),
        ('开', 'k'), ('发', 'f'), ('测', 'c'), ('试', 's'), ('报', 'b'),
        ('告', 'g'), ('总', 'z'), ('结', 'j'), ('计', 'j'), ('划', 'h'),
        ('方', 'f'), ('案', 'a'), ('备', 'b'), ('忘', 'w'), ('笔', 'b'),
        ('记', 'j'), ('简', 'j'), ('历', 'l'), ('合', 'h'), ('同', 't'),
        ('发', 'f'), ('票', 'p'), ('表', 'b'), ('格', 'g'), ('幻', 'h'),
        ('灯', 'd'), ('演', 'y'), ('示', 's'), ('下', 'x'), ('载', 'z'),
        ('临', 'l'), ('时', 's'), ('新', 'x'), ('建', 'j'), ('快', 'k'),
        ('捷', 'j'), ('方', 'f'), ('式', 's'), ('游', 'y'), ('戏', 'x'),
        ('米', 'm'), ('哈', 'h'), ('原', 'y'), ('神', 's'), ('星', 'x'),
        ('穹', 'q'), ('铁', 't'), ('道', 'd'), ('绝', 'j'), ('区', 'q'),
        ('零', 'l'), ('英', 'y'), ('雄', 'x'), ('联', 'l'), ('盟', 'm'),
        ('无', 'w'), ('畏', 'w'), ('契', 'q'), ('约', 'y'), ('守', 's'),
        ('望', 'w'), ('先', 'x'), ('锋', 'f'), ('和', 'h'), ('平', 'p'),
        ('精', 'j'), ('王', 'w'), ('者', 'z'), ('荣', 'r'), ('耀', 'y'),
        ('我', 'w'), ('的', 'd'), ('电', 'd'), ('脑', 'n'), ('此', 'c'),
        ('回', 'h'), ('收', 's'), ('站', 'z'), ('控', 'k'), ('制', 'z'),
        ('台', 't'), ('终', 'z'), ('端', 'd'), ('命', 'm'), ('令', 'l'),
        ('行', 'x'), ('管', 'g'), ('理', 'l'), ('助', 'z'), ('手', 's'),
        ('翻', 'f'), ('译', 'y'), ('词', 'c'), ('典', 'd'), ('输', 's'),
        ('入', 'r'), ('法', 'f'), ('搜', 's'), ('狗', 'g'), ('字', 'z'),
        ('体', 't'), ('素', 's'), ('材', 'c'), ('模', 'm'), ('板', 'b'),
        ('草', 'c'), ('稿', 'g'), ('终', 'z'), ('版', 'b'), ('修', 'x'),
        ('改', 'g'), ('导', 'd'), ('出', 'c'), ('备', 'b'), ('份', 'f'),
        ('数', 's'), ('据', 'j'), ('库', 'k'), ('密', 'm'), ('钥', 'y'),
        ('证', 'z'), ('明', 'm'), ('书', 's'), ('学', 'x'), ('习', 'x'),
        ('资', 'z'), ('料', 'l'), ('课', 'k'), ('程', 'c'), ('作', 'z'),
        ('业', 'y'), ('论', 'l'), ('参', 'c'), ('考', 'k'), ('清', 'q'),
        ('单', 'd'), ('日', 'r'), ('常', 'c'), ('周', 'z'), ('月', 'y'),
        ('年', 'n'), ('今', 'j'), ('天', 't'), ('昨', 'z'), ('明', 'm'),
        ('可', 'k'), ('爱', 'a'), ('小', 'x'), ('大', 'd'), ('全', 'q'),
        ('新', 'x'), ('旧', 'j'), ('红', 'h'), ('蓝', 'l'), ('白', 'b'),
        ('黑', 'h'), ('灰', 'h'), ('绿', 'l'), ('黄', 'h'), ('紫', 'z'),
        ('一', 'y'), ('二', 'e'), ('三', 's'), ('四', 's'), ('五', 'w'),
        ('六', 'l'), ('七', 'q'), ('八', 'b'), ('九', 'j'), ('十', 's'),
        ('中', 'z'), ('华', 'h'), ('人', 'r'), ('民', 'm'), ('共', 'g'),
        ('北', 'b'), ('京', 'j'), ('上', 's'), ('海', 'h'), ('广', 'g'),
        ('州', 'z'), ('深', 's'), ('圳', 'z'), ('杭', 'h'), ('成', 'c'),
        ('重', 'c'), ('庆', 'q'), ('南', 'n'), ('武', 'w'), ('汉', 'h'),
        ('西', 'x'), ('安', 'a'), ('苏', 's'), ('天', 't'), ('津', 'j'),
        ('天', 't'), ('气', 'q'), ('时', 's'), ('间', 'j'), ('生', 's'),
        ('活', 'h'), ('工', 'g'), ('作', 'z'), ('办', 'b'), ('公', 'g'),
        ('财', 'c'), ('务', 'w'), ('税', 's'), ('金', 'j'), ('融', 'r'),
        ('设', 's'), ('计', 'j'), ('原', 'y'), ('型', 'x'), ('交', 'j'),
        ('互', 'h'), ('界', 'j'), ('面', 'm'), ('动', 'd'), ('效', 'x'),
        ('插', 'c'), ('件', 'j'), ('扩', 'k'), ('展', 'z'), ('驱', 'q'),
        ('系', 'x'), ('统', 't'), ('更', 'g'), ('加', 'j'), ('速', 's'),
        ('清', 'q'), ('理', 'l'), ('安', 'a'), ('全', 'q'), ('杀', 's'),
        ('毒', 'd'), ('火', 'h'), ('墙', 'q'), ('代', 'd'), ('理', 'l'),
        ('节', 'j'), ('点', 'd'), ('配', 'p'), ('置', 'z'), ('脚', 'j'),
        ('本', 'b'), ('自', 'z'), ('动', 'd'), ('化', 'h'), ('批', 'p'),
        ('处', 'c'), ('理', 'l'), ('转', 'z'), ('换', 'h'), ('编', 'b'),
        ('辑', 'j'), ('器', 'q'), ('播', 'b'), ('放', 'f'), ('看', 'k'),
        ('画', 'h'), ('壁', 'b'), ('纸', 'z'), ('主', 'z'), ('题', 't'),
        ('冰', 'b'), ('瓷', 'c'), ('夜', 'y'), ('空', 'k'), ('净', 'j'),
    ];

    for &(k, v) in TABLE {
        if k == ch {
            return Some(v);
        }
    }
    None
}
