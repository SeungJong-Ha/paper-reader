//! converter/static_extract.py 이식. 규칙과 순서를 그대로 옮겼다 (Python 쪽이 기준).
//! 출력은 clean::clean_markdown()이 받는 Markdown과, 그 안에서 `img/이름`으로 가리키는 그림들.
use crate::pdfread::*;
use crate::Extracted;
use hayro::vello_cpu::Pixmap;
use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

fn re(p: &str) -> Regex { Regex::new(p).unwrap() }

static CAPTION_START: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^(Figure|Fig\.|Table|Algorithm|Listing)\s*([A-Z]?\d+)\s*[:.|]"));
const KNOWN_HEADINGS: &[&str] = &[
    "abstract", "references", "bibliography", "acknowledgements", "acknowledgments",
    "acknowledgement", "acknowledgment", "appendix", "appendices", "introduction",
    "related work", "conclusion", "conclusions", "ethics statement", "reproducibility statement",
    "impact statement", "broader impact", "broader impacts", "limitations", "supplementary material",
    "contents", "author contributions",
];
static ROMAN_HEADING: LazyLock<Regex> = LazyLock::new(|| re(r"^([IVX]{1,5})\.\s+([A-Z].{0,110})$"));
static NUMBERED_HEADING: LazyLock<Regex> =
    LazyLock::new(|| re(r"^((?:\d{1,2}|[A-H])(?:\.\d{1,2}){0,3})\.?\s+([A-Z].{0,110})$"));
static BULLET_RE: LazyLock<Regex> = LazyLock::new(|| re(r"^[•◦▪∙‣●○■□–]\s*"));
static SYMBOLS_RE: LazyLock<Regex> =
    LazyLock::new(|| re(r"^[\d()\[\]{}=+\-−:;,.|/<>!'′∗·×≤≥≈∈∼→←⊂⊆∀∃∑∏∫…]+$"));
static CODE_PUNCT: LazyLock<Regex> =
    LazyLock::new(|| re(r"[;{}()=\[\]<>*&|#/]|^\s*(if|for|while|return|int|char|void|fn|let|struct|def)\b"));

fn known(t: &str) -> bool { KNOWN_HEADINGS.contains(&t) }

// ───────────────────────── 파이썬 흉내 ─────────────────────────

/// str.strip(chars)
fn pstrip<'a>(s: &'a str, set: &str) -> &'a str { s.trim_matches(|c: char| set.contains(c)) }
/// round(x, 1)을 키로 (×10 정수)
fn r1(x: f64) -> i64 { (x * 10.0).round_ties_even() as i64 }
fn is_upper(s: &str) -> bool {
    let cased: Vec<char> = s.chars().filter(|c| c.is_uppercase() || c.is_lowercase()).collect();
    !cased.is_empty() && cased.iter().all(|c| c.is_uppercase())
}
fn title_case(s: &str) -> String {
    let mut out = String::new();
    let mut prev_cased = false;
    for c in s.chars() {
        let cased = c.is_uppercase() || c.is_lowercase();
        if cased {
            if prev_cased { out.extend(c.to_lowercase()) } else { out.extend(c.to_uppercase()) }
        } else { out.push(c) }
        prev_cased = cased;
    }
    out
}
/// Counter.most_common(1): 같은 수면 먼저 들어온 것
struct Counter<K: PartialEq + Clone> { v: Vec<(K, f64)> }
impl<K: PartialEq + Clone> Counter<K> {
    fn new() -> Self { Counter { v: vec![] } }
    fn add(&mut self, k: K, n: f64) {
        if let Some(e) = self.v.iter_mut().find(|e| e.0 == k) { e.1 += n } else { self.v.push((k, n)) }
    }
    fn top(&self) -> Option<K> {
        let mut best: Option<&(K, f64)> = None;
        for e in &self.v { if best.map(|b| e.1 > b.1).unwrap_or(true) { best = Some(e) } }
        best.map(|e| e.0.clone())
    }
}
fn strip_len(s: &str) -> usize { s.trim().chars().count() }

/// 줄 끝 하이픈 처리용 영어 낱말 사전
fn in_dict(w: &str) -> bool { crate::words::contains(w) }

fn is_word(w: &str) -> bool {
    let w = w.to_lowercase();
    if in_dict(&w) { return true; }
    for suf in ["s", "es", "ed", "d", "ing", "ly", "al", "ally", "er", "ers", "ions", "ity", "ies"] {
        if w.ends_with(suf) && w.chars().count() > suf.len() + 2 {
            let stem = &w[..w.len() - suf.len()];
            if in_dict(stem) || in_dict(&format!("{stem}e")) || (suf == "ies" && in_dict(&format!("{stem}y"))) {
                return true;
            }
        }
    }
    false
}

static HY_LEFT: LazyLock<Regex> = LazyLock::new(|| re(r"([A-Za-z]+)-$"));
static HY_RIGHT: LazyLock<Regex> = LazyLock::new(|| re(r"^([a-z]+)"));
static HY_COMPOUND: LazyLock<Regex> = LazyLock::new(|| re(r"\S-[A-Za-z]+-$"));
static DIGIT: LazyLock<Regex> = LazyLock::new(|| re(r"\d"));

/// 줄 끝 하이픈 처리: infor- + mation → information, state-of-the- + art → 유지.
pub fn dehyphen(a: &str, b: &str) -> String {
    let (m, n) = (HY_LEFT.captures(a), HY_RIGHT.captures(b));
    let (Some(m), Some(n)) = (m, n) else {
        return if a.ends_with('-') { format!("{a}{b}") } else { format!("{a} {b}") };
    };
    let (left, right) = (&m[1], &n[1]);
    if HY_COMPOUND.is_match(a) || is_upper(left) || DIGIT.is_match(left) {
        return format!("{a}{b}");
    }
    if is_word(&format!("{left}{right}")) { return format!("{}{b}", &a[..a.len() - 1]); }
    if is_word(left) && is_word(right) { return format!("{a}{b}"); }
    format!("{}{b}", &a[..a.len() - 1])
}

pub fn esc(t: &str) -> String {
    let mut o = String::with_capacity(t.len() + 8);
    for c in t.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '*' | '_' | '`' | '[' | ']' | '$' | '<' | '>' => { o.push('\\'); o.push(c) }
            _ => o.push(c),
        }
    }
    o
}

// ───────────────────────── 글자 덩어리 ─────────────────────────

#[derive(Clone)]
pub struct Block {
    pub rect: R,
    pub lines: Vec<Line>,
    pub kind: &'static str,
    pub size: f64,
    pub math: f64,
    pub bold: f64,
    pub text: String,
    pub font: String,
    /// 줄 번호 열이 붙은 코드 목록 (고정폭 글꼴이 아니어도 코드로 봄)
    pub force_code: bool,
}

fn family(font: &str) -> String {
    let f = font.rsplit('+').next().unwrap_or(font);
    f.chars().filter(|c| !c.is_ascii_digit()).collect()
}

impl Block {
    fn new(rect: R, lines: Vec<Line>) -> Block {
        let mut chars: Counter<i64> = Counter::new();
        let mut fonts: Counter<String> = Counter::new();
        let (mut mathc, mut boldc, mut total) = (0usize, 0usize, 0usize);
        for ln in &lines {
            for s in &ln.spans {
                let n = strip_len(&s.text);
                total += n;
                chars.add(r1(s.size), n as f64);
                fonts.add(family(&s.font), n as f64);
                if s.ismath { mathc += n }
                if s.bold { boldc += n }
            }
        }
        let text = lines.iter().map(|ln| ln.text().trim().to_string()).collect::<Vec<_>>().join(" ").trim().to_string();
        Block {
            rect, kind: "other",
            size: chars.top().map(|k| k as f64 / 10.0).unwrap_or(0.0),
            font: fonts.top().unwrap_or_default(),
            math: if total > 0 { mathc as f64 / total as f64 } else { 0.0 },
            bold: if total > 0 { boldc as f64 / total as f64 } else { 0.0 },
            text, lines, force_code: false,
        }
    }
}

fn union_lines(lines: &[Line]) -> R {
    let mut r = lines[0].bbox;
    for l in &lines[1..] { r = r.or(&l.bbox) }
    r
}

/// 양쪽 정렬로 낱말 사이가 넓으면 한 줄이 여러 줄로 쪼개짐 → 같은 높이끼리 다시 합침
pub fn merge_same_baseline(lines: Vec<Line>) -> Vec<Line> {
    let mut out: Vec<Line> = vec![];
    for ln in lines {
        let r = ln.bbox;
        let mut done = false;
        for o in out.iter_mut() {
            let q = o.bbox;
            let ov = q.y1.min(r.y1) - q.y0.max(r.y0);
            if ov > 0.6 * q.h().min(r.h()) && (r.x0 >= q.x1 - 1.0 || r.x1 <= q.x0 + 1.0) {
                o.spans.extend(ln.spans.iter().cloned());
                o.spans.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
                o.bbox = q.or(&r);
                done = true;
                break;
            }
        }
        if !done { out.push(Line { bbox: ln.bbox, spans: ln.spans, grp: ln.grp }) }
    }
    out.sort_by(|a, b| a.bbox.y0.round_ties_even().total_cmp(&b.bbox.y0.round_ties_even()).then(a.bbox.x0.total_cmp(&b.bbox.x0)));
    for ln in out.iter_mut() {
        for k in 0..ln.spans.len().saturating_sub(1) {
            let (bx0, bstart) = (ln.spans[k + 1].bbox.x0, ln.spans[k + 1].text.starts_with(' '));
            let a = &mut ln.spans[k];
            if bx0 - a.bbox.x1 > 0.15 * a.size && !a.text.ends_with(' ') && !bstart {
                let x1 = a.bbox.x1;
                a.chars.push(Ch { c: ' ', bbox: R::new(x1, a.bbox.y0, x1, a.bbox.y1) });
                a.text.push(' ');
            }
        }
    }
    out
}

/// ∫ 같은 큰 기호가 글자 하나짜리 덩어리로 떨어져 나온 경우, 같은 높이의 옆 줄에 다시 붙임
fn absorb_inline_fragments(blocks: Vec<(R, Vec<Line>)>) -> Vec<(R, Vec<Line>)> {
    let is_small = |ls: &Vec<Line>| ls.len() == 1 && strip_len(&ls[0].text()) <= 3;
    let (small, mut others): (Vec<_>, Vec<_>) = blocks.into_iter().partition(|(_, ls)| is_small(ls));
    let mut keep = vec![];
    for (r, ls) in small {
        let frag = &ls[0];
        let size = frag.spans.iter().map(|s| s.size).fold(f64::MIN, f64::max);
        let mut target: Option<(usize, usize)> = None;
        'outer: for (bi, (_, ls2)) in others.iter().enumerate() {
            for (li, ln) in ls2.iter().enumerate() {
                let q = ln.bbox;
                let ov = q.y1.min(frag.bbox.y1) - q.y0.max(frag.bbox.y0);
                let gap = (q.x0 - frag.bbox.x1).max(frag.bbox.x0 - q.x1).max(0.0);
                if ov > 0.5 * q.h().min(frag.bbox.h()) && gap < 3.0 * size {
                    target = Some((bi, li));
                    break 'outer;
                }
            }
        }
        match target {
            None => keep.push((r, ls)),
            Some((bi, li)) => {
                let t = &mut others[bi].1[li];
                t.spans.extend(frag.spans.iter().cloned());
                t.spans.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
                t.bbox = t.bbox.or(&frag.bbox);
            }
        }
    }
    others.extend(keep);
    others.into_iter().map(|(_, ls)| (union_lines(&ls), ls)).collect()
}

// ───────────────────────── 분류 ─────────────────────────

static DIGITS: LazyLock<Regex> = LazyLock::new(|| re(r"\d+"));
fn norm(t: &str) -> String { DIGITS.replace_all(&t.to_lowercase(), "#").trim().to_string() }
static PAGE_NO: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:[\divxlcIVXLC]{1,5}|Page \d+.*)$"));

fn block_raw_text(lines: &[Line]) -> String {
    lines.iter().map(|l| l.text()).collect::<Vec<_>>().join(" ")
}

/// 페이지마다 반복되는 머리말·꼬리말, 쪽 번호 제거
fn drop_running(pages: Vec<Vec<(R, Vec<Line>)>>, heights: &[f64]) -> Vec<Vec<(R, Vec<Line>)>> {
    let mut cnt: Counter<String> = Counter::new();
    for (pno, blocks) in pages.iter().enumerate() {
        let h = heights[pno];
        for (r, lines) in blocks {
            if r.y1 < 0.09 * h || r.y0 > 0.91 * h { cnt.add(norm(&block_raw_text(lines)), 1.0) }
        }
    }
    let lim = 2f64.max(pages.len() as f64 * 0.3);
    let rep: Vec<String> = cnt.v.iter().filter(|e| e.1 >= lim).map(|e| e.0.clone()).collect();
    pages.into_iter().enumerate().map(|(pno, blocks)| {
        let h = heights[pno];
        blocks.into_iter().filter(|(r, lines)| {
            let t = block_raw_text(lines);
            let t = t.trim();
            !((r.y1 < 0.09 * h || r.y0 > 0.91 * h) && (rep.contains(&norm(t)) || PAGE_NO.is_match(t)))
        }).collect()
    }).collect()
}

fn max_gap(ln: &Line) -> f64 {
    let (mut g, mut prev) = (0.0f64, None::<f64>);
    for s in &ln.spans {
        if let Some(p) = prev { g = g.max(s.bbox.x0 - p) }
        prev = Some(s.bbox.x1);
    }
    g
}

static ROMAN_A: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-H]\.\s+[A-Z]"));
static NUM_PREFIX: LazyLock<Regex> = LazyLock::new(|| re(r"^[\dA-H.]+\s+"));
static WORD3: LazyLock<Regex> = LazyLock::new(|| re(r"[A-Za-z]{3,}"));
static EQNUM_END: LazyLock<Regex> = LazyLock::new(|| re(r"\(\d{1,3}[a-z]?\)\s*$"));

fn classify(b: &Block, body: f64, colw: f64, body_font: &str) -> &'static str {
    let t = b.text.as_str();
    let nlines = b.lines.len();
    let widths: Vec<f64> = b.lines.iter().map(|l| l.bbox.w()).collect();
    let tabular = b.lines.iter().filter(|l| max_gap(l) > 1.6 * body).count() as f64 >= 1f64.max(nlines as f64 * 0.5);
    if CAPTION_START.is_match(t) { return "caption"; }
    let low_owned = NUM_PREFIX.replacen(t, 1, "").to_lowercase();
    let low = pstrip(&low_owned, " .:");
    let tl_owned = t.to_lowercase();
    let tl = pstrip(&tl_owned, " .:");
    let tlen = t.chars().count();
    if nlines <= 2 && tlen < 130 && b.size >= body * 0.7 && b.math < 0.3 && !t.ends_with('.') {
        let letters: Vec<char> = t.chars().filter(|c| c.is_alphabetic()).collect();
        let allcaps = letters.len() >= 4
            && letters.iter().filter(|c| c.is_uppercase()).count() as f64 >= 0.9 * letters.len() as f64;
        let spans: Vec<&Span> = b.lines.iter().flat_map(|l| l.spans.iter()).filter(|s| !s.text.trim().is_empty()).collect();
        let italic = !spans.is_empty() && spans.iter().all(|s| s.italic);
        if ROMAN_HEADING.is_match(t) && (allcaps || b.bold > 0.6) { return "heading"; }
        if ROMAN_A.is_match(t) && (italic || b.bold > 0.6) && nlines == 1 { return "heading"; }
        if known(tl) && allcaps && nlines == 1 { return "heading"; }
        if NUMBERED_HEADING.is_match(t) && (b.bold > 0.6 || allcaps) && b.size >= body * 0.8 { return "heading"; }
    }
    if nlines <= 3 && tlen < 130 && b.size >= body * 0.95 && b.math < 0.3 {
        let distinct = !body_font.is_empty() && b.font != body_font && !ITALIC_RE.is_match(&b.font)
            && !MONO_RE.is_match(&b.font) && !MATH_FONT_RE.is_match(&b.font);
        let strong = b.bold > 0.6 || b.size > body * 1.12 || distinct;
        if strong && (NUMBERED_HEADING.is_match(t) || known(tl) || known(low)) { return "heading"; }
        if strong && b.size > body * 1.12 && nlines <= 2 && !t.ends_with('.') { return "heading"; }
        if known(tl) && nlines == 1 { return "heading"; }
    }
    if b.lines.iter().all(is_mono_line) { return "other"; }
    let words = b.lines.iter().flat_map(|l| l.spans.iter()).filter(|s| !s.ismath)
        .map(|s| WORD3.find_iter(&s.text).count()).sum::<usize>();
    if b.math >= 0.25 && !tabular && words < 6 {
        let avg = b.lines.iter().map(|l| l.text().chars().count()).sum::<usize>() as f64 / nlines as f64;
        if avg < 110.0 { return "math"; }
    }
    let maxw = widths.iter().cloned().fold(f64::MIN, f64::max);
    if EQNUM_END.is_match(t) && b.math > 0.05 && words < 6 && maxw < colw * 1.02 && nlines <= 4 { return "math"; }
    if !tabular && (b.size - body).abs() <= body * 0.13 && b.math < 0.35 {
        let sw: f64 = widths.iter().sum();
        if (nlines >= 2 && sw / nlines as f64 >= colw * 0.55) || (nlines == 1 && tlen >= 50) { return "prose"; }
    }
    "other"
}

// ───────────────────────── 그림·표 영역 ─────────────────────────

fn graphics_rects(images: &[R], clusters: &[R], pr: &R) -> Vec<R> {
    images.iter().chain(clusters.iter())
        .filter(|r| r.w() > 4.0 && r.h() > 4.0 && r.and(pr).area() > 60.0)
        .map(|r| r.and(pr)).collect()
}

/// 캡션마다 그림·표 영역을 정함. 반환: [(캡션 덩어리 번호, 영역, 종류)], 쓰인 덩어리 번호
fn find_float_regions(blocks: &[Block], gfx: &[R], page_rect: &R, colbox: (f64, f64)) -> (Vec<(usize, R, String)>, Vec<usize>) {
    let mut used: Vec<usize> = vec![];
    let mut regions = vec![];
    let mid = page_rect.w() / 2.0;
    let inside_gfx = |b: &Block| gfx.iter().any(|g| b.rect.and(g).area() > 0.7 * b.rect.area().max(1.0));
    for (ci, cap) in blocks.iter().enumerate() {
        if cap.kind != "caption" { continue; }
        let word = CAPTION_START.captures(&cap.text).unwrap()[1].to_lowercase();
        let (mut sx0, mut sx1) = if cap.rect.x0 < mid - 20.0 && cap.rect.x1 > mid + 20.0 { colbox }
            else if cap.rect.x1 <= mid + 20.0 { (colbox.0, mid) } else { (mid, colbox.1) };
        sx0 = sx0.min(cap.rect.x0);
        sx1 = sx1.max(cap.rect.x1);
        let span = R::new(sx0, 0.0, sx1, 0.0);
        let gather = |direction: i32, used: &Vec<usize>| -> (Option<R>, Vec<usize>) {
            // (거리, 덩어리 번호 또는 None(그래픽), 상자)
            let mut cand: Vec<(f64, Option<usize>, R)> = vec![];
            let items = blocks.iter().enumerate().filter(|(i, _)| *i != ci && !used.contains(i)).map(|(i, b)| (Some(i), b.rect))
                .chain(gfx.iter().map(|g| (None, *g)));
            for (bi, r) in items {
                if overlap_x(&r, &span) < 0.5 * r.w().max(1.0) { continue; }
                if direction < 0 && r.y1 <= cap.rect.y0 + 2.0 { cand.push((cap.rect.y0 - r.y1, bi, r)) }
                else if direction > 0 && r.y0 >= cap.rect.y1 - 2.0 { cand.push((r.y0 - cap.rect.y1, bi, r)) }
            }
            cand.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut region: Option<R> = None;
            let mut got = vec![];
            let mut edge = if direction < 0 { cap.rect.y0 } else { cap.rect.y1 };
            for (_, bi, r) in cand {
                let gap = if direction < 0 { edge - r.y1 } else { r.y0 - edge };
                if region.is_some() && gap > 28.0 { break; }
                if let Some(i) = bi {
                    let it = &blocks[i];
                    if it.kind == "heading" || it.kind == "caption" || (it.kind == "prose" && !inside_gfx(it)) {
                        if region.map(|g| !g.intersects(&it.rect)).unwrap_or(true) { break; }
                    }
                    got.push(i);
                }
                region = Some(region.map(|g| g.or(&r)).unwrap_or(r));
                edge = if direction < 0 { edge.min(r.y0) } else { edge.max(r.y1) };
            }
            (region, got)
        };
        let first = if word.starts_with("fig") { -1 } else { 1 };
        let (mut region, mut got) = gather(first, &used);
        if region.map(|r| r.h() < 8.0).unwrap_or(true) {
            (region, got) = gather(-first, &used);
        }
        let Some(region) = region else { continue };
        if region.h() < 8.0 { continue; }
        used.extend(got);
        regions.push((ci, region, word));
    }
    (regions, used)
}

// ───────────────────────── 인라인 글자 ─────────────────────────

/// 문장 속 수식을 원본에서 잘라 인라인 그림으로 넣기 위한 문맥 (쪽마다 바꿈)
struct Inline {
    on: bool,
    page: usize,
    page_rect: R,
    pix: Option<Pixmap>,
    n: usize,
    body: f64,
    dpi: f64,
}

#[derive(Clone)]
struct Piece { span: usize, space: bool, text: String, bbox: R, chars: Vec<Ch> }

struct Ex<'d> {
    doc: &'d Doc,
    il: Inline,
    images: HashMap<String, Vec<u8>>,
}

impl<'d> Ex<'d> {
    fn page_pix(&mut self) -> &Pixmap {
        if self.il.pix.is_none() {
            let pr = self.il.page_rect;
            self.il.pix = Some(self.doc.render_clip(self.il.page, &pr, self.il.dpi, true));
        }
        self.il.pix.as_ref().unwrap()
    }

    /// 쪽 그림에서 r 영역을 잘라 투명한 여백을 깎음. 반환: (PNG, 실제 잉크 영역 pt)
    fn crop_ink(&mut self, r: &R) -> Option<(Vec<u8>, R)> {
        let k = self.il.dpi / 72.0;
        let pix = self.page_pix();
        let (pw, ph) = (pix.width() as i64, pix.height() as i64);
        let ix0 = ((r.x0 * k) as i64).max(0);
        let iy0 = ((r.y0 * k) as i64).max(0);
        let ix1 = ((r.x1 * k) as i64 + 1).min(pw);
        let iy1 = ((r.y1 * k) as i64 + 1).min(ph);
        if ix0 >= ix1 || iy0 >= iy1 { return None; }
        let data = pix.data();
        let a = |x: i64, y: i64| data[(y * pw + x) as usize].a;
        let rows: Vec<i64> = (iy0..iy1).filter(|&y| (ix0..ix1).any(|x| a(x, y) > 8)).collect();
        if rows.is_empty() { return None; }
        let cols: Vec<i64> = (ix0..ix1).filter(|&x| (iy0..iy1).any(|y| a(x, y) > 8)).collect();
        let (tx0, ty0, tx1, ty1) = (cols[0], rows[0], cols[cols.len() - 1] + 1, rows[rows.len() - 1] + 1);
        let (w, h) = ((tx1 - tx0) as u16, (ty1 - ty0) as u16);
        let mut sub = Pixmap::new(w, h);
        {
            let d = sub.data_mut();
            for y in 0..h as i64 {
                for x in 0..w as i64 {
                    d[(y * w as i64 + x) as usize] = data[((ty0 + y) * pw + tx0 + x) as usize];
                }
            }
        }
        Some((png_of(&sub), R::new(tx0 as f64 / k, ty0 as f64 / k, tx1 as f64 / k, ty1 as f64 / k)))
    }

    fn inline_math_md(&mut self, pieces: &[Piece], base: f64, msize: f64, alt: &str) -> String {
        let mut r = pieces[0].bbox;
        for pc in &pieces[1..] { r = r.or(&pc.bbox) }
        // 글꼴 상자가 큰 기호(∫, ∼)가 위아래 줄을 침범하지 않게 줄 높이로 제한
        let r = R::new(r.x0 - 0.4, r.y0.max(base - 0.98 * msize), r.x1 + 0.4, r.y1.min(base + 0.34 * msize));
        let rr = r.and(&self.il.page_rect);
        let got = if rr.is_empty() { None } else { self.crop_ink(&rr) };
        let Some((png, ink)) = got else { return esc(alt) };
        self.il.n += 1;
        let name = format!("m{}.png", self.il.n);
        self.images.insert(name.clone(), png);
        let body = self.il.body;
        let (pad_l, pad_r) = ((ink.x0 - r.x0) / body, (r.x1 - ink.x1) / body);
        let mut style = format!("height:{:.2}em;vertical-align:{:.2}em", ink.h() / body, -(ink.y1 - base) / body);
        if pad_l > 0.08 || pad_r > 0.08 {
            style += &format!(";margin:0 {:.2}em 0 {:.2}em", pad_r.max(0.0), pad_l.max(0.0));
        }
        let alt = esc(alt).replace('\n', " ");
        format!("![{alt}](img/{name}){{.im style=\"{style}\"}}")
    }

    fn line_markup(&mut self, ln: &Line) -> String {
        let spans = &ln.spans;
        let mut main: Counter<(i64, i64)> = Counter::new();
        for s in spans.iter().filter(|s| !s.ismath) { main.add((r1(s.size), r1(s.origin.1)), s.text.chars().count() as f64) }
        if main.v.is_empty() {
            for s in spans { main.add((r1(s.size), r1(s.origin.1)), s.text.chars().count() as f64) }
        }
        let Some((ms, mb)) = main.top() else { return String::new() };
        let (msize, base) = (ms as f64 / 10.0, mb as f64 / 10.0);

        // 겹쳐 찍힌 글자(각주 기호 중복 등) 버리기
        let mut kept: Vec<&Span> = vec![];
        let mut x1: Option<f64> = None;
        for s in spans {
            if let Some(x) = x1 { if s.bbox.x0 < x - 0.5 * s.size && !s.text.trim().is_empty() { continue; } }
            kept.push(s);
            if !s.text.trim().is_empty() { x1 = Some(x1.unwrap_or(0.0).max(s.bbox.x1)) }
        }
        let pieces = pieces_of(&kept);

        // 낱말(공백으로 나뉜 덩어리) 단위로 수식인지 판단
        let mut words: Vec<Vec<Piece>> = vec![];
        let mut cur: Vec<Piece> = vec![];
        for pc in pieces {
            if pc.space {
                if !cur.is_empty() { words.push(std::mem::take(&mut cur)) }
                words.push(vec![pc]);
            } else { cur.push(pc) }
        }
        if !cur.is_empty() { words.push(cur) }

        let nonsp: Vec<&&Span> = kept.iter().filter(|s| !s.text.trim().is_empty()).collect();
        let tot = nonsp.iter().map(|s| strip_len(&s.text)).sum::<usize>().max(1) as f64;
        let line_bold = nonsp.iter().filter(|s| s.bold).map(|s| strip_len(&s.text)).sum::<usize>() as f64 / tot > 0.6;
        let line_italic = nonsp.iter().filter(|s| s.italic).map(|s| strip_len(&s.text)).sum::<usize>() as f64 / tot > 0.6;

        let kind = |w: &Vec<Piece>| -> &'static str {
            if w[0].space { return "space"; }
            let txt: String = w.iter().map(|p| p.text.as_str()).collect();
            let is_m: Vec<bool> = w.iter().map(|p| kept[p.span].ismath).collect();
            if is_m.iter().any(|&m| m) {
                let plain: String = w.iter().zip(&is_m).filter(|(_, m)| !**m).flat_map(|(p, _)| p.text.chars())
                    .filter(|c| c.is_ascii_alphabetic()).collect();
                if plain.len() >= 2 && w.iter().zip(&is_m).filter(|(_, m)| **m).all(|(p, _)| {
                    let s = kept[p.span];
                    s.size < msize * 0.85 && style_of(s, msize, base) == "sup"
                }) { return "text"; }
                return "math";
            }
            let small: Vec<bool> = w.iter().map(|p| kept[p.span].size < msize * 0.85).collect();
            if small.iter().any(|&s| s) {
                let rest: String = w.iter().zip(&small).filter(|(_, s)| !**s).map(|(p, _)| p.text.as_str()).collect();
                let n = strip_len(&rest);
                if n > 0 && n <= 2 { return "math"; }
            }
            if SYMBOLS_RE.is_match(&txt) { return "sym"; }
            let core: Vec<char> = txt.chars().filter(|c| c.is_alphanumeric() || *c == '_').collect();
            let st = kept[w[0].span];
            if core.len() == 1 && core[0].is_alphabetic() && ((st.bold && !line_bold) || (st.italic && !line_italic)) {
                return "math";
            }
            "text"
        };
        let kinds: Vec<&str> = words.iter().map(|w| kind(w)).collect();
        let mut out: Vec<(&str, String)> = vec![];
        let (mut i, n) = (0usize, words.len());
        while i < n {
            if self.il.on && kinds[i] == "math" {
                let (mut j, mut last_math) = (i, i);
                while j + 1 < n && matches!(kinds[j + 1], "space" | "math" | "sym") {
                    j += 1;
                    if kinds[j] == "math" { last_math = j }
                    else if kinds[j] == "sym" {
                        let t: String = words[j].iter().map(|p| p.text.as_str()).collect();
                        if !matches!(t.as_str(), "." | "," | ";" | ":") {
                            if j + 1 < n && kinds[j + 1] != "text" { last_math = j }
                        }
                    }
                }
                let mut grp: Vec<Piece> = words[i..=last_math].iter().flatten().filter(|p| !p.space).cloned().collect();
                let mut alt: String = words[i..=last_math].iter().flatten().map(|p| p.text.as_str()).collect::<String>().trim().to_string();
                let mut tail = String::new();
                let lastp = grp.last_mut().unwrap();
                while lastp.chars.len() > 1 && ".,;:".contains(lastp.chars.last().unwrap().c) {
                    tail.insert(0, lastp.chars.last().unwrap().c);
                    lastp.chars.pop();
                    let mut bb = lastp.chars[0].bbox;
                    for c in &lastp.chars[1..] { bb = bb.or(&c.bbox) }
                    lastp.bbox = bb;
                    alt.pop();
                }
                let md = self.inline_math_md(&grp, base, msize, &alt);
                out.push(("raw", md + &tail));
                i = last_math + 1;
                continue;
            }
            for pc in &words[i] {
                let st = if pc.space { "space" } else { style_of(kept[pc.span], msize, base) };
                if st != "space" && out.len() >= 2 && out[out.len() - 1].0 == "space" && out[out.len() - 2].0 == st
                    && matches!(st, "b" | "bi" | "i") {
                    let sp = out.pop().unwrap();
                    out.last_mut().unwrap().1 += &sp.1;
                }
                if let Some(l) = out.last_mut().filter(|l| l.0 == st) { l.1 += &pc.text } else { out.push((st, pc.text.clone())) }
            }
            i += 1;
        }
        let mut res = String::new();
        for (st, t) in out {
            if st == "raw" { res += &t; continue; }
            if st == "space" { res.push(' '); continue; }
            let core = t.trim();
            if core.is_empty() { res.push(' '); continue; }
            match st {
                "sup" => { res += "^"; res += &esc(core).replace(' ', "\\ "); res += "^"; }
                "sub" => { res += "~"; res += &esc(core).replace(' ', "\\ "); res += "~"; }
                "mono" => { res += "`"; res += &core.replace('`', "'"); res += "`"; }
                _ => {
                    let w = match st { "b" => "**", "bi" => "***", "i" => "*", _ => "" };
                    res += w; res += &esc(&WS.replace_all(core, " ")); res += w;
                }
            }
        }
        SP2.replace_all(&res, " ").into_owned()
    }

    fn join_lines(&mut self, lines: &[Line]) -> String {
        let mut text = String::new();
        for ln in lines {
            let mut t = self.line_markup(ln).trim().to_string();
            if let (Some(m1), Some(m2)) = (HY_STAR_END.captures(&text), HY_STAR_START.captures(&t)) {
                if m1[1] == m2[1] {              // **mem-** + **ory** → **memory**
                    let (a, b) = (m1[1].len(), m2[1].len());
                    text.truncate(text.len() - a);
                    t = t[b..].to_string();
                }
            }
            if text.is_empty() { text = t }
            else if text.ends_with('-') { text = dehyphen(&text, &t) }
            else { text.push(' '); text += &t }
        }
        WS2.replace_all(&text, " ").trim().to_string()
    }

    fn text_paragraphs(&mut self, lines: &[Line]) -> Vec<String> {
        let mut groups: Vec<Vec<Line>> = vec![];
        let mut cur: Vec<Line> = vec![];
        for ln in lines {
            let raw = ln.text();
            if BULLET_RE.is_match(raw.trim()) && !cur.is_empty() { groups.push(std::mem::take(&mut cur)) }
            cur.push(ln.clone());
        }
        if !cur.is_empty() { groups.push(cur) }
        let mut out = vec![];
        for g in groups {
            let mut t = self.join_lines(&g);
            if BULLET_RE.is_match(&t) { t = format!("- {}", BULLET_RE.replace(&t, "")) }
            else if NUM_DOT.is_match(&t) { t = t.replacen('.', "\\.", 1) }
            else if t.starts_with('#') || t.starts_with('|') || t.starts_with('>') || t.starts_with("+ ")
                || t.starts_with("- ") || t.starts_with(':') { t = format!("\\{t}") }
            out.push(t);
        }
        out
    }

    /// 그림·표 영역을 그림 파일로. 사진은 JPEG, 선·글자 위주는 PNG 중 작은 쪽. 반환: 파일 이름
    fn render_float(&mut self, pno: usize, rect: &R, page_rect: &R, stem: &str) -> String {
        let pad = 2.0;
        let r = R::new(rect.x0 - pad, rect.y0 - pad, rect.x1 + pad, rect.y1 + pad).and(page_rect);
        let dpi = 200f64.min(((1400.0 / r.w().max(1.0)) * 72.0).floor());
        let pm = self.doc.render_clip(pno, &r, dpi, false);
        let png = png_of(&pm);
        let jpg = jpeg_of(&pm, 82);
        let (ext, data) = if !jpg.is_empty() && (jpg.len() as f64) < png.len() as f64 * 0.6 { ("jpg", jpg) } else { ("png", png) };
        let name = format!("{stem}.{ext}");
        self.images.insert(name.clone(), data);
        name
    }

    /// 코드 줄들을 원본 그대로 잘라 그림으로 (글자로 다시 짜 맞추면 들여쓰기·기호가 어색해짐)
    fn code_md(&mut self, pno: usize, lines: &[Line], page_rect: &R, name: &str) -> String {
        let r = union_lines(lines);
        let rr = self.render_eq_dpi(pno, &r, page_rect, name, 300.0);
        let w = rr.w() / self.il.body;
        format!("::: code\n![](img/{name}){{style=\"width:{:.2}em\"}}\n:::", w)
    }

    /// 수식 영역을 배경이 투명한 고해상도 PNG로 (다크 테마에서는 앱이 색을 뒤집음)
    fn render_eq(&mut self, pno: usize, rect: &R, page_rect: &R, name: &str) -> R {
        self.render_eq_dpi(pno, rect, page_rect, name, 400.0)
    }

    fn render_eq_dpi(&mut self, pno: usize, rect: &R, page_rect: &R, name: &str, dpi: f64) -> R {
        let pad = 1.5;
        let r = R::new(rect.x0 - pad, rect.y0 - pad, rect.x1 + pad, rect.y1 + pad).and(page_rect);
        let pm = self.doc.render_clip(pno, &r, dpi, true);
        self.images.insert(name.to_string(), png_of(&pm));
        r
    }
}

static WS: LazyLock<Regex> = LazyLock::new(|| re(r"\s+"));
static WS2: LazyLock<Regex> = LazyLock::new(|| re(r"\s{2,}"));
static SP2: LazyLock<Regex> = LazyLock::new(|| re(r" {2,}"));
static HY_STAR_END: LazyLock<Regex> = LazyLock::new(|| re(r"-(\*{1,3})$"));
static HY_STAR_START: LazyLock<Regex> = LazyLock::new(|| re(r"^(\*{1,3})[a-z]"));
static NUM_DOT: LazyLock<Regex> = LazyLock::new(|| re(r"^\d+\.\s"));
static ALPHA: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z]+$"));

/// 글자 조각: 공백 / 공백 아닌 덩어리로 나눔 (스타일은 원래 span에서)
fn pieces_of(spans: &[&Span]) -> Vec<Piece> {
    let mut out: Vec<Piece> = vec![];
    for (si, s) in spans.iter().enumerate() {
        let mut cur: Option<usize> = None;
        for ch in &s.chars {
            let sp = ch.c.is_whitespace();
            match cur {
                Some(k) if out[k].space == sp => {
                    let p = &mut out[k];
                    p.text.push(ch.c);
                    p.bbox = p.bbox.or(&ch.bbox);
                    p.chars.push(ch.clone());
                }
                _ => {
                    out.push(Piece { span: si, space: sp, text: ch.c.to_string(), bbox: ch.bbox, chars: vec![ch.clone()] });
                    cur = Some(out.len() - 1);
                }
            }
        }
    }
    // 글자 사이가 벌어졌는데 공백 글자가 없으면 공백 넣기
    let mut res: Vec<Piece> = vec![];
    for pc in out {
        if let Some(l) = res.last() {
            if !pc.space && !l.space && pc.span != l.span && pc.bbox.x0 - l.bbox.x1 > 0.18 * spans[pc.span].size {
                res.push(Piece { span: pc.span, space: true, text: " ".into(), bbox: pc.bbox, chars: vec![] });
            }
        }
        res.push(pc);
    }
    res
}

fn style_of(s: &Span, msize: f64, base: f64) -> &'static str {
    let small = s.size < msize * 0.85;
    let dy = s.origin.1 - base;
    if small && dy < -0.12 * msize { return "sup"; }
    if small && dy > 0.08 * msize { return "sub"; }
    if s.mono { return "mono"; }
    if s.bold && s.italic { return "bi"; }
    if s.bold { return "b"; }
    if s.italic || (s.mathit && ALPHA.is_match(s.text.trim())) { return "i"; }
    ""
}

static LINE_NO: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*\d{1,3}\s*$"));

/// 고정폭 글자가 대부분인 줄. 연산자만 수식 글꼴로 찍힌 코드(= · ( ))도 있어 수식 글꼴은 따로 셈
fn is_mono_line(ln: &Line) -> bool {
    let (mut tot, mut mono, mut mathc) = (0usize, 0usize, 0usize);
    for (i, s) in ln.spans.iter().enumerate() {
        if i == 0 && !s.mono && LINE_NO.is_match(&s.text) && ln.spans.len() > 1 { continue; }
        let n = s.text.chars().filter(|&c| c != ' ').count();
        tot += n;
        if s.mono { mono += n } else if s.ismath { mathc += n }
    }
    tot > 0 && mono as f64 / (tot.saturating_sub(mathc)).max(1) as f64 >= 0.8 && mono as f64 / tot as f64 >= 0.5
}

/// 고정폭 줄을 들여쓰기·낱말 간격을 살려 글자로. x0: 코드 덩어리의 왼쪽 끝
fn code_line_text(ln: &Line, x0: f64, charw: f64) -> String {
    let (mut out, mut cur_x) = (String::new(), x0);
    for s in &ln.spans {
        for ch in &s.chars {
            if ch.c == ' ' { continue; }
            let gap = ((ch.bbox.x0 - cur_x) / charw).round_ties_even();
            if gap > 0.0 { out += &" ".repeat(gap as usize) }
            else if !out.is_empty() && !out.ends_with(' ') && ch.bbox.x0 - cur_x > 0.25 * charw { out.push(' ') }
            out.push(ch.c);
            cur_x = cur_x.max(ch.bbox.x1);
        }
    }
    out.trim_end().to_string()
}

static LINE_NOS: LazyLock<Regex> = LazyLock::new(|| re(r"^\d{1,3}(?:\s+\d{1,3})*$"));

/// 코드 목록의 줄 번호 열이 따로 떨어진 덩어리("4 5 6 7")를 옆 코드 덩어리에 붙임
fn absorb_line_numbers(blocks: &mut Vec<Block>, body: f64) {
    let is_code = |b: &Block| b.lines.iter().any(is_mono_line);
    let mut k = 0;
    while k < blocks.len() {
        let b = &blocks[k];
        if !LINE_NOS.is_match(b.text.trim()) || is_code(b) { k += 1; continue; }
        let r = b.rect;
        let nums = b.text.split_whitespace().count();
        let target = (0..blocks.len()).find(|&j| j != k && {
            let c = &blocks[j];
            let cr = c.rect;
            let vov = r.y1.min(cr.y1) - r.y0.max(cr.y0);
            let gap = (cr.x0 - r.x1).max(r.x0 - cr.x1);
            let near = gap < 3.0 * body && r.x0 < cr.x1;
            // 이미 코드인 덩어리 옆이거나, 번호가 여럿인 열이 글 덩어리 왼쪽에 나란히 붙은 경우
            (is_code(c) && near && vov > -0.5 * body)
                || (nums >= 2 && near && r.x1 <= cr.x0 + 2.0 && vov > 0.6 * r.h().min(cr.h())
                    && !matches!(c.kind, "heading" | "caption" | "title"))
        });
        match target {
            Some(j) => {
                let nb = blocks.remove(k);
                let j = if j > k { j - 1 } else { j };
                let mut lines = std::mem::take(&mut blocks[j].lines);
                lines.extend(nb.lines);
                lines.sort_by(|a, b| a.bbox.y0.total_cmp(&b.bbox.y0).then(a.bbox.x0.total_cmp(&b.bbox.x0)));
                let kind = blocks[j].kind;
                let force = blocks[j].force_code || !is_code(&blocks[j]);
                let rr = blocks[j].rect.or(&nb.rect);
                blocks[j] = Block::new(rr, lines);
                blocks[j].kind = kind;
                blocks[j].force_code = force;
            }
            None => k += 1,
        }
    }
}

fn lead_num(l: &Line) -> Option<u32> {
    let t = l.text();
    let first = t.trim_start().split_whitespace().next().unwrap_or("");
    if !first.is_empty() && first.len() <= 3 && first.chars().all(|c| c.is_ascii_digit()) { first.parse().ok() } else { None }
}

/// 줄 번호가 달린 코드 목록이 줄마다 따로 떨어진 덩어리로 나온 경우: 번호 붙은 짧은 덩어리들이
/// 세로로 이어지면 그 영역 전체를 코드 목록 하나로 묶음 (그 안의 다른 조각도 함께)
fn group_listings(blocks: Vec<Block>, body: f64) -> Vec<Block> {
    let seed = |b: &Block| !matches!(b.kind, "heading" | "caption" | "title" | "math")
        && ((b.kind != "prose" && b.lines.len() <= 4 && b.lines.iter().all(|l| lead_num(l).is_some()))
            || numbered_listing(&b.lines));
    let seeds: Vec<usize> = (0..blocks.len()).filter(|&i| seed(&blocks[i])).collect();
    if seeds.is_empty() { return blocks; }
    // 가까운 씨앗끼리 묶기
    let mut grp: Vec<Vec<usize>> = vec![];
    for &i in &seeds {
        let r = blocks[i].rect;
        let hit: Vec<usize> = (0..grp.len()).filter(|&g| grp[g].iter().any(|&j| {
            let q = blocks[j].rect;
            let vgap = (r.y0 - q.y1).max(q.y0 - r.y1);
            let hgap = (r.x0 - q.x1).max(q.x0 - r.x1);
            vgap < 2.0 * body && hgap < 4.0 * body
        })).collect();
        let mut merged = vec![i];
        for &g in hit.iter().rev() { merged.extend(grp.remove(g)); }
        grp.push(merged);
    }
    let mut taken = vec![false; blocks.len()];
    let mut out_extra = vec![];
    for g in grp {
        let nlines: usize = g.iter().map(|&i| blocks[i].lines.len()).sum();
        if nlines < 3 { continue; }
        let mut nums: Vec<u32> = g.iter().flat_map(|&i| blocks[i].lines.iter().filter_map(lead_num)).collect();
        nums.sort(); nums.dedup();
        if nums.len() < 3 || nums.windows(2).filter(|w| w[1] - w[0] <= 2).count() + 1 < nums.len() * 2 / 3 { continue; }
        let mut r = blocks[g[0]].rect;
        for &i in &g[1..] { r = r.or(&blocks[i].rect); }
        // 바로 위아래에 붙은, 줄 번호로 시작하는 덩어리(번호 일부가 빠져 목록으로 안 잡힌 것)도 포함
        let mut members: Vec<usize> = g.clone();
        let mut grew = true;
        while grew {
            grew = false;
            for (j, b) in blocks.iter().enumerate() {
                if members.contains(&j) || matches!(b.kind, "heading" | "caption" | "title") { continue; }
                let vgap = (b.rect.y0 - r.y1).max(r.y0 - b.rect.y1);
                if vgap < 1.0 * body && (b.rect.x0 - r.x0).abs() < 2.0 * body
                    && b.lines.first().and_then(lead_num).is_some() && b.lines.last().and_then(lead_num).is_some() {
                    members.push(j);
                    r = r.or(&b.rect);
                    grew = true;
                }
            }
        }
        // 영역 안(가운데가 들어오는) 다른 짧은 조각도 포함
        for (j, b) in blocks.iter().enumerate() {
            if members.contains(&j) || matches!(b.kind, "heading" | "caption" | "title") { continue; }
            let (cx, cy) = ((b.rect.x0 + b.rect.x1) / 2.0, (b.rect.y0 + b.rect.y1) / 2.0);
            let wide = R::new(r.x0 - body, r.y0 - 0.3 * body, r.x1 + 6.0 * body, r.y1 + 0.3 * body);
            // 가운데가 영역 안에 있거나, 영역 안에서 시작해 오른쪽으로 길게 뻗은 줄
            let starts_inside = b.rect.x0 >= r.x0 - body && b.rect.x0 < r.x1 && cy > wide.y0 && cy < wide.y1;
            if ((cx > wide.x0 && cx < wide.x1 && cy > wide.y0 && cy < wide.y1) || starts_inside) && b.lines.len() <= 4 {
                members.push(j);
            }
        }
        let mut lines: Vec<Line> = vec![];
        let mut rr = r;
        for &j in &members { taken[j] = true; lines.extend(blocks[j].lines.iter().cloned()); rr = rr.or(&blocks[j].rect); }
        lines.sort_by(|a, b| a.bbox.y0.total_cmp(&b.bbox.y0).then(a.bbox.x0.total_cmp(&b.bbox.x0)));
        let mut nb = Block::new(rr, lines);
        nb.kind = "other";
        nb.force_code = true;
        out_extra.push(nb);
    }
    let mut res: Vec<Block> = blocks.into_iter().enumerate().filter(|(i, _)| !taken[*i]).map(|(_, b)| b).collect();
    res.extend(out_extra);
    res
}

/// 줄마다 1, 2, 3…처럼 이어지는 줄 번호로 시작하는 덩어리 = 코드 목록
pub fn numbered_listing(lines: &[Line]) -> bool {
    let nums: Vec<Option<u32>> = lines.iter().map(|l| {
        let t = l.text();
        let first = t.trim_start().split_whitespace().next().unwrap_or("");
        if first.len() <= 3 && !first.is_empty() && first.chars().all(|c| c.is_ascii_digit()) { first.parse().ok() } else { None }
    }).collect();
    let got: Vec<u32> = nums.iter().flatten().copied().collect();
    got.len() >= 3 && got.len() as f64 >= 0.7 * lines.len() as f64
        && got.windows(2).all(|w| w[1] > w[0] && w[1] - w[0] <= 3)
}

static URLISH: LazyLock<Regex> = LazyLock::new(|| re(r"https?:|www\.|@\w+\.\w"));

/// 덩어리를 코드 줄 묶음과 글 줄 묶음으로 나눔. 반환: [("code"|"text", lines)]
fn block_runs(lines: &[Line]) -> Vec<(&'static str, Vec<Line>)> {
    // 줄 번호만 있는 줄(코드 목록의 빈 줄)은 앞뒤 줄을 따라감
    let numonly: Vec<bool> = lines.iter().map(|l| LINE_NOS.is_match(l.text().trim())).collect();
    let raw: Vec<bool> = lines.iter().map(is_mono_line).collect();
    let flags: Vec<bool> = (0..lines.len()).map(|i| {
        if !numonly[i] { return raw[i]; }
        let prev = (0..i).rev().find(|&j| !numonly[j]).map(|j| raw[j]);
        let next = (i + 1..lines.len()).find(|&j| !numonly[j]).map(|j| raw[j]);
        prev.unwrap_or(false) || next.unwrap_or(false)
    }).collect();
    if !flags.iter().any(|&f| f) { return vec![("text", lines.to_vec())]; }
    let mut runs: Vec<(&'static str, Vec<Line>)> = vec![];
    for (ln, f) in lines.iter().zip(flags) {
        let k = if f { "code" } else { "text" };
        match runs.last_mut() { Some(r) if r.0 == k => r.1.push(ln.clone()), _ => runs.push((k, vec![ln.clone()])) }
    }
    let nruns = runs.len();
    let mut out: Vec<(&'static str, Vec<Line>)> = vec![];
    for (mut k, ls) in runs {
        if k == "code" {
            let txt = ls.iter().map(|l| l.text()).collect::<Vec<_>>().join(" ");
            if URLISH.is_match(&txt) { k = "text" }
            else if !(ls.len() >= 2 && CODE_PUNCT.is_match(&txt))
                && !(ls.len() == 1 && nruns == 1 && CODE_PUNCT.is_match(&txt) && txt.chars().count() < 120) { k = "text" }
        }
        match out.last_mut() { Some(o) if o.0 == "text" && k == "text" => o.1.extend(ls), _ => out.push((k, ls)) }
    }
    out
}

#[allow(dead_code)]
fn code_block_md(lines: &[Line]) -> String {
    let mut ws: Vec<f64> = lines.iter().flat_map(|l| l.spans.iter()).filter(|s| s.mono)
        .flat_map(|s| s.chars.iter()).filter(|c| !c.c.is_whitespace()).map(|c| c.bbox.w()).collect();
    ws.sort_by(|a, b| a.total_cmp(b));
    let charw = if ws.is_empty() { 5.0 } else { ws[ws.len() / 2] };
    let x0 = lines.iter().map(|l| l.bbox.x0).fold(f64::MAX, f64::min);
    let body = lines.iter().map(|l| code_line_text(l, x0, charw)).collect::<Vec<_>>().join("\n");
    format!("```\n{}\n```", body.replace("```", "'''"))
}

// ───────────────────────── 전체 ─────────────────────────

#[derive(Clone)]
enum El { Float(usize, R, String), Block(usize), Image(R), Math(Vec<usize>) }

/// 띠(band) 단위 2단 정렬
fn order_elements(elems: Vec<(R, El)>, page_rect: &R) -> Vec<(R, El)> {
    let mid = page_rect.w() / 2.0;
    let tol = page_rect.w() * 0.04;
    let (mut full, mut left, mut right) = (vec![], vec![], vec![]);
    for (k, e) in elems.iter().enumerate() {
        let r = e.0;
        if r.x0 < mid - tol && r.x1 > mid + tol { full.push(k) }
        else if (r.x0 + r.x1) / 2.0 < mid { left.push(k) } else { right.push(k) }
    }
    if right.is_empty() {
        let mut v = elems;
        v.sort_by(|a, b| a.0.y0.round_ties_even().total_cmp(&b.0.y0.round_ties_even()).then(a.0.x0.total_cmp(&b.0.x0)));
        return v;
    }
    full.sort_by(|&a, &b| elems[a].0.y0.total_cmp(&elems[b].0.y0));
    let mut out: Vec<usize> = vec![];
    let mut prev = -1e9;
    let mut bounds: Vec<f64> = full.iter().map(|&f| elems[f].0.y0).collect();
    bounds.push(1e9);
    for (k, &ylim) in bounds.iter().enumerate() {
        let inband = |i: &usize| { let r = elems[*i].0; let cy = (r.y0 + r.y1) / 2.0; prev <= cy && cy < ylim };
        let mut l: Vec<usize> = left.iter().cloned().filter(inband).collect();
        l.sort_by(|&a, &b| elems[a].0.y0.total_cmp(&elems[b].0.y0));
        let mut rr: Vec<usize> = right.iter().cloned().filter(inband).collect();
        rr.sort_by(|&a, &b| elems[a].0.y0.total_cmp(&elems[b].0.y0));
        out.extend(l);
        out.extend(rr);
        if k < full.len() { out.push(full[k]); prev = elems[full[k]].0.y1 - 1.0 }
    }
    let mut seen = vec![false; elems.len()];
    for &i in &out { seen[i] = true }
    for i in 0..elems.len() { if !seen[i] { out.push(i) } }
    out.into_iter().map(|i| elems[i].clone()).collect()
}

fn side(r: &R, page_rect: &R) -> char {
    let (mid, tol) = (page_rect.w() / 2.0, page_rect.w() * 0.04);
    if r.x0 < mid - tol && r.x1 > mid + tol { return 'F'; }
    if (r.x0 + r.x1) / 2.0 < mid { 'L' } else { 'R' }
}

/// ∑·∏의 위아래 첨자, 식 번호, 왼쪽 변처럼 따로 떨어진 조각을 같은 높이 띠 기준으로 한 수식으로 묶음
fn group_display_math(blocks: Vec<Block>, body: f64, page_rect: &R) -> Vec<Block> {
    let mut order: Vec<usize> = (0..blocks.len()).filter(|&i| blocks[i].kind == "math").collect();
    order.sort_by(|&a, &b| blocks[a].rect.y0.total_cmp(&blocks[b].rect.y0));
    let mut taken = vec![false; blocks.len()];
    let mut out = vec![];
    for mi in order {
        if taken[mi] { continue; }
        let mut group = vec![mi];
        let mut big = blocks[mi].rect;
        let sd = side(&big, page_rect);
        let mut changed = true;
        while changed {
            changed = false;
            for (bi, b) in blocks.iter().enumerate() {
                if taken[bi] || group.contains(&bi) || b.kind == "heading" || b.kind == "caption" { continue; }
                if b.kind == "prose" && b.lines.len() > 1 { continue; }
                let words: usize = b.lines.iter().flat_map(|l| l.spans.iter()).filter(|s| !s.ismath).map(|s| s.text.as_str())
                    .collect::<Vec<_>>().join(" ").pipe(|t| WORD3.find_iter(&t).count());
                if words >= 6 { continue; }
                let sb = side(&b.rect, page_rect);
                if sd != 'F' && sb != 'F' && sb != sd { continue; }
                if b.rect.y0 < big.y1 + 0.3 * body && b.rect.y1 > big.y0 - 0.3 * body {
                    if b.kind == "prose" {
                        let ov = b.rect.y1.min(big.y1) - b.rect.y0.max(big.y0);
                        if ov < 0.6 * b.rect.h() { continue; }
                    }
                    group.push(bi);
                    big = big.or(&b.rect);
                    changed = true;
                }
            }
        }
        for &g in &group { taken[g] = true }
        let mut lines: Vec<Line> = group.iter().flat_map(|&g| blocks[g].lines.iter().cloned()).collect();
        lines.sort_by(|a, b| a.bbox.y0.total_cmp(&b.bbox.y0).then(a.bbox.x0.total_cmp(&b.bbox.x0)));
        let mut nb = Block::new(big, lines);
        nb.kind = "math";
        out.push(nb);
    }
    let mut res: Vec<Block> = blocks.into_iter().enumerate().filter(|(i, _)| !taken[*i]).map(|(_, b)| b).collect();
    res.extend(out);
    res
}

trait Pipe: Sized { fn pipe<T>(self, f: impl FnOnce(Self) -> T) -> T { f(self) } }
impl<T> Pipe for T {}

static REF_NUM: LazyLock<Regex> = LazyLock::new(|| re(r"^\[\d{1,3}\]"));
static REF_START: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-ZÀ-Ž][^\s,]*,? "));

/// 참고문헌 줄 흐름 → 항목 목록. [n] 번호, 내어쓰기, 항목 사이 간격 순으로 판단.
fn split_refs(lines: Vec<Line>, body: f64) -> Vec<Vec<Line>> {
    if lines.is_empty() { return vec![]; }
    let texts: Vec<String> = lines.iter().map(|l| l.text().trim().to_string()).collect();
    let numbered = texts.iter().filter(|t| REF_NUM.is_match(t)).count() >= 3;
    let mut xs: Vec<f64> = lines.iter().map(|l| l.bbox.x0).collect();
    xs.sort_by(|a, b| a.total_cmp(b));
    let col_left = |x: f64| xs.iter().cloned().filter(|v| (v - x).abs() < 30.0).fold(f64::MAX, f64::min).pipe(|m| if m == f64::MAX { x } else { m });
    let hanging = lines.iter().filter(|l| l.bbox.x0 > col_left(l.bbox.x0) + 4.0).count() as f64 > lines.len() as f64 * 0.3;
    let mut pitches: Vec<f64> = lines.windows(2).map(|w| w[1].bbox.y0 - w[0].bbox.y0).filter(|&d| 0.0 < d && d < body * 3.0).collect();
    pitches.sort_by(|a, b| a.total_cmp(b));
    let pitch = if pitches.is_empty() { body * 1.2 } else { pitches[pitches.len() / 3] };
    let mut entries: Vec<Vec<Line>> = vec![];
    for (i, ln) in lines.iter().enumerate() {
        let t = &texts[i];
        if entries.is_empty() { entries.push(vec![ln.clone()]); continue; }
        let prev = &lines[i - 1];
        let dy = ln.bbox.y0 - prev.bbox.y0;
        let jumped = dy < 0.0 || dy > body * 3.0;
        let new = if numbered { REF_NUM.is_match(t) }
            else if hanging { ln.bbox.x0 <= col_left(ln.bbox.x0) + 2.0 }
            else if jumped { texts[i - 1].ends_with('.') && REF_START.is_match(t) }
            else { dy > pitch * 1.25 };
        if new { entries.push(vec![ln.clone()]) } else { entries.last_mut().unwrap().push(ln.clone()) }
    }
    entries
}

static TITLE_NUM: LazyLock<Regex> = LazyLock::new(|| re(r"^\d{1,2}(\.\d+)*\.?\s"));
static TITLE_VENUE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)conference|proceedings|symposium|workshop|journal|vol\.|arxiv|preprint"));

/// 첫 쪽 위쪽 절반에서 가장 큰 글씨 덩어리 (본문의 1.15배 이상). 위아래로 붙은 같은 크기 덩어리도 제목.
fn pick_title(blocks: &[Block], body: f64, page_rect: &R) -> Vec<usize> {
    let ok = |b: &Block| {
        let t = &b.text;
        let n = t.chars().count();
        let tl = t.to_lowercase();
        b.rect.y0 < page_rect.h() * 0.5 && (8..=300).contains(&n) && b.kind != "caption" && b.kind != "math"
            && b.size >= body * 1.15 && !known(pstrip(&tl, " .:")) && !TITLE_NUM.is_match(t) && !TITLE_VENUE.is_match(t)
    };
    let cands: Vec<usize> = (0..blocks.len()).filter(|&i| ok(&blocks[i])).collect();
    if cands.is_empty() { return vec![]; }
    // max(key=(round(size,1), -y0)): 같은 값이면 먼저 나온 것
    let mut top = cands[0];
    for &c in &cands[1..] {
        let (a, b) = (&blocks[c], &blocks[top]);
        if (r1(a.size), -a.rect.y0) > (r1(b.size), -b.rect.y0) { top = c }
    }
    let ts = blocks[top].size;
    let near: Vec<usize> = cands.iter().cloned().filter(|&c| c != top && (blocks[c].size - ts).abs() < 1f64.max(ts * 0.08)).collect();
    let mut out = vec![top];
    let mut grown = true;
    while grown {
        grown = false;
        let lo = out.iter().map(|&o| blocks[o].rect.y0).fold(f64::MAX, f64::min);
        let hi = out.iter().map(|&o| blocks[o].rect.y1).fold(f64::MIN, f64::max);
        for &b in &near {
            if out.contains(&b) { continue; }
            let r = blocks[b].rect;
            let d1 = r.y0 - hi;
            let d2 = lo - r.y1;
            if ((-1.0..ts * 1.2).contains(&d1) || (-1.0..ts * 1.2).contains(&d2))
                && out.iter().any(|&o| overlap_x(&r, &blocks[o].rect) > 0.0) {
                out.push(b);
                grown = true;
            }
        }
    }
    out.sort_by(|&a, &b| blocks[a].rect.y0.total_cmp(&blocks[b].rect.y0));
    out
}

/// 줄 앞의 글자 k개를 지움
fn drop_prefix(ln: &mut Line, mut k: usize) {
    for sp in ln.spans.iter_mut() {
        if k == 0 { break; }
        let n = k.min(sp.chars.len());
        sp.chars.drain(..n);
        sp.text = sp.chars.iter().map(|c| c.c).collect();
        k -= n;
    }
    ln.spans.retain(|s| !s.text.is_empty());
}

/// ACM Digital Library 등이 앞에 붙이는 표지 쪽 (제목·인용 수·내려받기 정보만 있음)
fn is_publisher_cover(blocks: &[(R, Vec<Line>)]) -> bool {
    let t: String = blocks.iter().flat_map(|(_, ls)| ls.iter().map(|l| l.text() + "\n")).collect();
    (t.contains("Latest updates") && t.contains("dl.acm.org"))
        || (t.contains("PDF Download") && t.contains("Citation in BibTeX"))
        || (t.contains("Open access to the Proceedings") && t.contains("sponsored by") && t.chars().count() < 2500)
}

static STRIP_MARK: LazyLock<Regex> = LazyLock::new(|| re(r"[*`^~]"));
/// re.sub(r"[*`^~]|\\(?=.)", "", t)
fn strip_marks(t: &str) -> String {
    let t = STRIP_MARK.replace_all(t, "");
    let cs: Vec<char> = t.chars().collect();
    let mut o = String::new();
    for (i, &c) in cs.iter().enumerate() {
        if c == '\\' && i + 1 < cs.len() && cs[i + 1] != '\n' { continue; }
        o.push(c);
    }
    o
}
static EQNUM_SPAN: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*\(\d{1,3}[a-z]?\)\s*$"));
static ABSTRACT_RE: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*(Abstract|ABSTRACT)\s*[—–:.-]\s*"));
static NUM_ONLY: LazyLock<Regex> = LazyLock::new(|| re(r"^\d{1,3}$"));
static AH: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-H]$"));

/// 글자 정보가 있는 PDF인지 (스캔본이 아닌지): 앞 6쪽의 쪽당 글자 수
pub fn has_text_layer(pdf: &[u8]) -> bool {
    let Ok(doc) = Doc::open(pdf) else { return false };
    let n = doc.page_count().min(6);
    if n == 0 { return false; }
    let tot: usize = (0..n).map(|i| doc.page_text_len_and(i, &[]).0).sum();
    tot >= 300 * n
}

pub fn extract_static(pdf: &[u8]) -> Result<Extracted, String> {
    let doc = Doc::open(pdf)?;
    let np = doc.page_count();
    let infos: Vec<PageInfo> = (0..np).map(|i| doc.info(i)).collect();
    let mut raw: Vec<Vec<(R, Vec<Line>)>> = (0..np).map(|i| {
        let blocks: Vec<(R, Vec<Line>)> = doc.raw_blocks(i).into_iter().map(|(_, ls)| {
            let ls = merge_same_baseline(ls);
            (union_lines(&ls), ls)
        }).collect();
        absorb_inline_fragments(blocks)
    }).collect();
    let start = if np > 1 && is_publisher_cover(&raw[0]) { 1 } else { 0 };
    for i in 0..start { raw[i] = vec![] }
    let heights: Vec<f64> = infos.iter().map(|p| p.rect.h()).collect();
    let raw = drop_running(raw, &heights);

    let mut sizes: Counter<i64> = Counter::new();
    for blocks in &raw { for (_, ls) in blocks { for ln in ls { for s in &ln.spans {
        if !s.ismath { sizes.add(r1(s.size), strip_len(&s.text) as f64) }
    }}}}
    let body = sizes.top().map(|k| k as f64 / 10.0).unwrap_or(10.0);
    let mut fonts: Counter<String> = Counter::new();
    for blocks in &raw { for (_, ls) in blocks { for ln in ls { for s in &ln.spans {
        if (s.size - body).abs() < 0.6 { fonts.add(family(&s.font), strip_len(&s.text) as f64) }
    }}}}
    let body_font = fonts.top().unwrap_or_default();

    // 본문 영역(좌우 여백)과 단 폭
    let xs0: Vec<f64> = raw.iter().flatten().map(|(r, _)| r.x0).collect();
    let xs1: Vec<f64> = raw.iter().flatten().map(|(r, _)| r.x1).collect();
    let w0 = infos.first().map(|p| p.rect.w()).unwrap_or(612.0);
    let colbox = (
        if xs0.is_empty() { 50.0 } else { xs0.iter().cloned().fold(f64::MAX, f64::min) },
        if xs1.is_empty() { w0 - 50.0 } else { xs1.iter().cloned().fold(f64::MIN, f64::max) },
    );
    let mut widths: Counter<i64> = Counter::new();
    for (_, ls) in raw.iter().flatten() { for ln in ls {
        if !ln.spans.is_empty() && (r1(ln.spans[0].size) as f64 / 10.0 - body).abs() < 0.6 {
            widths.add((ln.bbox.w() / 10.0).round_ties_even() as i64 * 10, 1.0)
        }
    }}
    let colw = widths.top().map(|w| w as f64).unwrap_or(colbox.1 - colbox.0);
    let debug = std::env::var("P2H_DEBUG").is_ok();
    if debug { eprintln!("body {body} font {body_font} colw {colw} colbox {colbox:?}"); }

    let mut ex = Ex {
        doc: &doc,
        il: Inline { on: false, page: 0, page_rect: R::default(), pix: None, n: 0, body, dpi: 400.0 },
        images: HashMap::new(),
    };
    let mut md: Vec<String> = vec![];
    let mut title_done: Option<usize> = None;
    let mut roman_seen = false;
    let mut unbold = false;
    let mut in_refs = false;
    let mut refs_entries: Vec<Line> = vec![];
    let (mut n_eq, mut n_fig) = (0usize, 0usize);
    // 코드 블록 이어 붙이기: (md 위치, 쪽, 줄들, 그림 이름)
    let mut code_prev: Option<(usize, usize, Vec<Line>, String)> = None;
    let mut n_code = 0usize;

    let flush_refs = |ex: &mut Ex, md: &mut Vec<String>, refs_entries: &mut Vec<Line>| {
        ex.il.on = false;
        // 번호 [n]이 따로 떨어진 덩어리로 나오는 경우(IEEE): 같은 쪽·같은 단 안에서 같은 높이 줄끼리 합침
        let mut merged: Vec<Line> = vec![];
        let mut grp: Vec<Line> = vec![];
        for ln in std::mem::take(refs_entries) {
            if !grp.is_empty() && ln.grp != grp[0].grp { merged.extend(merge_same_baseline(std::mem::take(&mut grp))) }
            grp.push(ln);
        }
        if !grp.is_empty() { merged.extend(merge_same_baseline(grp)) }
        for entry in split_refs(merged, body) { let t = ex.join_lines(&entry); md.push(t) }
        ex.il.on = true;
    };

    for (pno, raw_page) in raw.into_iter().enumerate() {
        if pno < start { continue; }
        if pno > start && !in_refs {
            // 원본 PDF 쪽이 바뀌는 자리 (보이지 않음, 앱 오른쪽 위에 쪽 번호로 표시)
            md.push(format!("::: {{.pg data-p={} data-n={np}}}\n:::", pno + 1));
        }
        let page_rect = infos[pno].rect;
        let mut blocks: Vec<Block> = vec![];
        for (r, mut lines) in raw_page {
            let mut r = r;
            // 문단 덩어리 맨 앞에 붙은 절 제목 줄 떼어 내기 ("2.1 Benchmarks…" + 본문)
            if lines.len() > 1 {
                let head = Block::new(lines[0].bbox, lines[..1].to_vec());
                let rest_font = Block::new(r, lines[1..].to_vec()).font;
                if classify(&head, body, colw, &body_font) == "heading" && head.font != rest_font {
                    blocks.push(head);
                    lines.remove(0);
                    r = union_lines(&lines);
                }
            }
            blocks.push(Block::new(r, lines));
        }
        for b in blocks.iter_mut() { b.kind = classify(b, body, colw, &body_font) }
        absorb_line_numbers(&mut blocks, body);
        let mut blocks = group_listings(blocks, body);
        if debug {
            for b in &blocks { eprintln!("p{pno} {:>8} {:5.1} [{:.0},{:.0},{:.0},{:.0}] n{} {}", b.kind, b.size, b.rect.x0, b.rect.y0, b.rect.x1, b.rect.y1, b.lines.len(), b.text.chars().take(70).collect::<String>()); }
        }
        if pno == start {
            let tbs = pick_title(&blocks, body, &page_rect);
            for &t in &tbs { blocks[t].kind = "title" }
            // 제목과 첫 절(Abstract 등) 사이에서 "제목"으로 잡힌 큰 글씨 = 저자·소속 줄
            if let Some(&last) = tbs.last() {
                let first_sec = blocks.iter().filter(|b| b.kind == "heading" && (NUMBERED_HEADING.is_match(&b.text)
                    || ROMAN_HEADING.is_match(&b.text) || known(pstrip(&b.text.to_lowercase(), " .:"))))
                    .map(|b| b.rect.y0).fold(1e9, f64::min);
                let ty1 = blocks[last].rect.y1;
                for b in blocks.iter_mut() {
                    if b.kind == "heading" && ty1 <= b.rect.y0 && b.rect.y0 < first_sec { b.kind = "other" }
                }
            }
        }
        ex.il = Inline { on: true, page: pno, page_rect, pix: None, n: ex.il.n, body, dpi: 400.0 };
        if in_refs {
            for b in blocks.iter_mut() { if b.kind != "heading" { b.kind = "ref" } }
        }
        let mut blocks = group_display_math(blocks, body, &page_rect);
        let (imgs, clusters) = doc.graphics(pno);
        let gfx = graphics_rects(&imgs, &clusters, &page_rect);
        let (regions, used) = find_float_regions(&blocks, &gfx, &page_rect, colbox);
        let mut region_rects: Vec<R> = regions.iter().map(|r| r.1).collect();
        if debug { for (c, r, w) in &regions { eprintln!("p{pno} REGION {w} [{:.0},{:.0},{:.0},{:.0}] cap={}", r.x0, r.y0, r.x1, r.y1, blocks[*c].text.chars().take(40).collect::<String>()) } eprintln!("p{pno} gfx {:?}", gfx.iter().map(|g| (g.x0 as i32, g.y0 as i32, g.x1 as i32, g.y1 as i32)).collect::<Vec<_>>()); }

        let mut elems: Vec<(R, El)> = vec![];
        for (cap, r, word) in &regions { elems.push((r.or(&blocks[*cap].rect), El::Float(*cap, *r, word.clone()))) }
        for (bi, b) in blocks.iter().enumerate() {
            if used.contains(&bi) || (b.kind == "caption" && regions.iter().any(|r| r.0 == bi)) { continue; }
            if region_rects.iter().any(|rr| b.rect.and(rr).area() > 0.6 * b.rect.area().max(1.0)) { continue; }
            elems.push((b.rect, El::Block(bi)));
        }
        // 캡션 없는 큰 그림
        let n_regions = region_rects.len();
        for g in &gfx {
            if g.w() > 80.0 && g.h() > 50.0 && !region_rects[..n_regions].iter().any(|rr| g.intersects(rr))
                && !region_rects[n_regions..].iter().any(|rr| g.intersects(rr)) {
                // 스캔한 옛 논문: 쪽 전체를 덮는 사진 위에 글자 층이 얹혀 있음 → 그림으로 자르지 않음
                let scan_bg = g.area() > 0.6 * page_rect.area() && imgs.iter().any(|r| g.and(r).area() > 0.8 * g.area());
                if !scan_bg && !blocks.iter().any(|b| b.kind == "prose" && g.intersects(&b.rect)) {
                    elems.push((*g, El::Image(*g)));
                    region_rects.push(*g);
                }
            }
        }
        let elems: Vec<(R, El)> = elems.into_iter().filter(|(r, e)| {
            !(matches!(e, El::Block(bi) if blocks[*bi].kind != "prose")
                && region_rects.iter().any(|rr| rr != r && (r.inside(rr) || r.and(rr).area() > 0.6 * r.area().max(1.0))))
        }).collect();
        let ordered = order_elements(elems, &page_rect);

        // 이어지는 수식 덩어리 합치기
        let mut merged: Vec<(R, El)> = vec![];
        for (r, e) in ordered {
            if let El::Block(bi) = e {
                if blocks[bi].kind == "math" {
                    if let Some((pr, El::Math(v))) = merged.last_mut() {
                        if r.y0 - pr.y1 < body * 1.6 && overlap_x(&r, pr) > 0.0 {
                            *pr = pr.or(&r);
                            v.push(bi);
                            continue;
                        }
                    }
                    merged.push((r, El::Math(vec![bi])));
                    continue;
                }
            }
            merged.push((r, e));
        }

        for (rect, e) in merged {
            match e {
                El::Float(cap, r, word) => {
                    n_fig += 1;
                    let name = ex.render_float(pno, &r, &page_rect, &format!("p{}-{}", pno + 1, n_fig));
                    let cap_txt = ex.join_lines(&blocks[cap].lines);
                    if word.starts_with("fig") { md.push(format!("![](img/{name})")); md.push(cap_txt) }
                    else { md.push(cap_txt); md.push(format!("![](img/{name})")) }
                }
                El::Image(g) => {
                    n_fig += 1;
                    let name = ex.render_float(pno, &g, &page_rect, &format!("p{}-{}", pno + 1, n_fig));
                    md.push(format!("![](img/{name})"));
                }
                El::Math(bis) => {
                    n_eq += 1;
                    let mut num: Option<String> = None;
                    let mut body_rect: Option<R> = None;
                    let grp = rect;
                    for bi in &bis {
                        for ln in &blocks[*bi].lines {
                            // 오른쪽 끝의 식 번호 "(3)"은 그림에서 빼고 글자로
                            for (i, sp) in ln.spans.iter().enumerate() {
                                let rightmost = i == ln.spans.len() - 1;
                                if rightmost && EQNUM_SPAN.is_match(&sp.text) && sp.bbox.x0 > (grp.x0 + grp.x1) / 2.0 {
                                    num = Some(sp.text.trim().to_string());
                                    continue;
                                }
                                if sp.text.trim().is_empty() { continue; }
                                body_rect = Some(body_rect.map(|b| b.or(&sp.bbox)).unwrap_or(sp.bbox));
                            }
                        }
                    }
                    let Some(br) = body_rect else { continue };
                    let name = format!("eq{n_eq}.png");
                    let r = ex.render_eq(pno, &br, &page_rect, &name);
                    let w_em = r.w() / body;
                    let numtxt = num.map(|n| format!("[{n}]{{.eqnum}}")).unwrap_or_default();
                    md.push(format!("::: eq\n![](img/{name}){{style=\"width:max(min({:.2}em,100%),{:.2}em)\"}}{numtxt}\n:::", w_em, w_em * 0.75));
                }
                El::Block(bi) => {
                    let kind = blocks[bi].kind;
                    if kind == "title" {
                        ex.il.on = false;
                        let t = strip_marks(&ex.join_lines(&blocks[bi].lines)).trim().to_string();
                        ex.il.on = true;
                        match title_done { Some(k) => { md[k].push(' '); md[k] += &t } None => { md.push(format!("# {t}")); title_done = Some(md.len() - 1) } }
                        continue;
                    }
                    if kind == "heading" {
                        unbold = false;
                        ex.il.on = false;
                        let mut t = strip_marks(&ex.join_lines(&blocks[bi].lines)).trim().to_string();
                        ex.il.on = true;
                        let low_o = NUM_PREFIX.replacen(&t, 1, "").to_lowercase();
                        let low = pstrip(&low_o, " .:").to_string();
                        if in_refs { flush_refs(&mut ex, &mut md, &mut refs_entries) }
                        in_refs = low == "references" || low == "bibliography";
                        let tl = t.to_lowercase();
                        let mut m = NUMBERED_HEADING.captures(&t).map(|c| (c[1].to_string(), c[2].to_string()));
                        let rm = ROMAN_HEADING.captures(&t).map(|c| (c[1].to_string(), c[2].to_string()));
                        let level;
                        if rm.is_some() { roman_seen = true; level = 2; m = rm }
                        else if m.is_some() && !known(pstrip(&tl, " .:")) {
                            let g1 = &m.as_ref().unwrap().0;
                            let mut lv = 2 + g1.matches('.').count();
                            if roman_seen && AH.is_match(g1) && !in_refs { lv = 3 }
                            level = lv;
                        } else { level = 2 }
                        if is_upper(&t) && t.chars().count() > 3 {
                            t = match &m { None => title_case(&t), Some((a, b)) => format!("{a}. {}", title_case(b)) };
                        }
                        md.push(format!("{} {t}", "#".repeat(level.min(5))));
                        if in_refs {
                            let br = blocks[bi].rect;
                            for later in blocks.iter_mut() {
                                if (later.rect.y0 > br.y0 || later.rect.x0 > br.x1) && later.kind != "heading" { later.kind = "ref" }
                            }
                        }
                        continue;
                    }
                    if in_refs || kind == "ref" {
                        in_refs = true;
                        let sd = side(&blocks[bi].rect, &page_rect);
                        for ln in blocks[bi].lines.iter_mut() { ln.grp = Some((pno, sd)) }
                        refs_entries.extend(blocks[bi].lines.iter().cloned());
                        continue;
                    }
                    let b = &mut blocks[bi];
                    if unbold && b.bold > 0.7 {          // IEEE 초록의 다음 덩어리
                        for ln in b.lines.iter_mut() { for sp in ln.spans.iter_mut() { sp.bold = false; sp.italic = false } }
                    } else if unbold { unbold = false }
                    let first: String = b.lines[0].text();
                    if let Some(ab) = ABSTRACT_RE.find(&first) {
                        if !in_refs && b.text.chars().count() > 200 {
                            // IEEE식 "Abstract—본문…" (굵은 글씨로 이어짐) → 제목 + 보통 글씨 문단
                            md.push("## Abstract".into());
                            let k = first[..ab.end()].chars().count();
                            drop_prefix(&mut b.lines[0], k);
                            if b.bold > 0.7 {
                                unbold = true;
                                for ln in b.lines.iter_mut() { for sp in ln.spans.iter_mut() { sp.bold = false; sp.italic = false } }
                            }
                        }
                    }
                    let b = blocks[bi].clone();
                    if NUM_ONLY.is_match(&b.text) {
                        if let Some((idx, pg, ls, name)) = code_prev.as_mut() {
                            if *idx + 1 == md.len() && *pg == pno {      // 코드 목록의 빈 줄 (줄 번호만 있음)
                                ls.extend(b.lines.iter().cloned());
                                *md.last_mut().unwrap() = ex.code_md(pno, ls, &page_rect, name);
                                continue;
                            }
                        }
                    }
                    let runs = if b.force_code || numbered_listing(&b.lines) { vec![("code", b.lines.clone())] } else { block_runs(&b.lines) };
                    for (k, lines) in runs {
                        if k != "code" { let ps = ex.text_paragraphs(&lines); md.extend(ps); continue; }
                        // 들여쓴 줄이 따로 떨어진 덩어리로 나오므로, 바로 앞 코드 블록에 이어 붙임
                        // (줄 끝 주석처럼 떨어져 나온 조각이 이미 그린 코드 줄 오른쪽에 겹쳐도 이어 붙임)
                        let cont = code_prev.as_ref().map(|(idx, pg, ls, _)| *idx + 1 == md.len() && *pg == pno && {
                            let d = lines[0].bbox.y0 - ls.last().unwrap().bbox.y1;
                            (-1.0 <= d && d < body * 2.5) || lines.iter().any(|ln| ls.iter().any(|o| {
                                ln.bbox.intersects(&R::new(o.bbox.x0, o.bbox.y0, 1e4, o.bbox.y1))
                            }))
                        }).unwrap_or(false);
                        if cont {
                            let cp = code_prev.as_mut().unwrap();
                            cp.2.extend(lines);
                            *md.last_mut().unwrap() = ex.code_md(pno, &cp.2, &page_rect, &cp.3);
                        } else {
                            n_code += 1;
                            let name = format!("code{n_code}.png");
                            md.push(ex.code_md(pno, &lines, &page_rect, &name));
                            code_prev = Some((md.len() - 1, pno, lines, name));
                        }
                    }
                }
            }
        }
        let _ = &mut blocks;
    }
    flush_refs(&mut ex, &mut md, &mut refs_entries);
    let text = md.join("\n\n") + "\n";
    Ok(Extracted { md: text, images: ex.images })
}

/// JPEG (품질 q). 흰 배경에 그렸으므로 알파는 버림
fn jpeg_of(pm: &Pixmap, q: u8) -> Vec<u8> {
    let (w, h) = (pm.width(), pm.height());
    let mut rgb = Vec::with_capacity(w as usize * h as usize * 3);
    for p in pm.data() { rgb.extend_from_slice(&[p.r, p.g, p.b]) }
    let mut out = vec![];
    let enc = jpeg_encoder::Encoder::new(&mut out, q);
    if enc.encode(&rgb, w, h, jpeg_encoder::ColorType::Rgb).is_err() { return vec![] }
    out
}
