//! paper2epub.py의 clean_markdown()/add_links() 이식.
//! 잡음 제거 → 잘린 문단 합치기 → 웹소설식 덩어리 나누기 → 제목 정규화 → 링크 달기.
//! Python과 같은 결과(바이트 단위)를 내는 것이 목표라, 글자 수는 모두 char 단위로 센다.
use fancy_regex::Regex as FRegex;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

macro_rules! re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pat).unwrap());
    };
}
macro_rules! fre {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<FRegex> = LazyLock::new(|| FRegex::new($pat).unwrap());
    };
}

const CHUNK_CHARS: usize = 360; // 덩어리 하나의 목표 길이(글자 수)

// ───────────── Python 문자열 함수 흉내 ─────────────

pub(crate) fn isspace(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}
pub(crate) fn strip(s: &str) -> &str {
    s.trim_matches(isspace)
}
fn lstrip(s: &str) -> &str {
    s.trim_start_matches(isspace)
}
fn rstrip(s: &str) -> &str {
    s.trim_end_matches(isspace)
}
fn clen(s: &str) -> usize {
    s.chars().count()
}

/// str.splitlines()
pub(crate) fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if matches!(c, '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}') {
            out.push(&s[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r' {
                if let Some(&(_, '\n')) = it.peek() {
                    it.next();
                    end += 1;
                }
            }
            start = end;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

fn fsub(re: &FRegex, text: &str, f: impl Fn(&fancy_regex::Captures) -> String) -> String {
    re.replace_all(text, |c: &fancy_regex::Captures| f(c)).into_owned()
}

// ───────────── 2단계: Markdown 정리 ─────────────

const SPECIAL_SECTIONS: &[&str] = &[
    "abstract", "references", "bibliography", "acknowledgements", "acknowledgments",
    "acknowledgement", "acknowledgment", "appendix", "appendices", "conclusion",
    "conclusions", "introduction", "related work", "supplementary material",
];

re!(FENCE_RE, r"^(```|~~~)");
re!(HEADING_RE, r"^(#{1,6})\s+(.*?)\s*#*\s*$");

fn clean_heading_text(t: &str) -> String {
    re!(A, r"<span[^>]*>\s*</span>");
    re!(B, r"</?(b|strong|i|em)>");
    re!(C, r"^\*(.*)\*$");
    re!(WS, r"\s+");
    let t = A.replace_all(t, "");
    let t = B.replace_all(&t, "");
    let t = t.replace("**", "").replace("__", "");
    let t = C.replace(strip(&t), "$1").into_owned();
    strip(&WS.replace_all(&t, " ")).to_string()
}

fn looks_like_section(text: &str) -> bool {
    re!(A, r"^[0-9ivxIVX]+(\.[0-9]+)*\.?\s+");
    re!(B, r"^[a-z]\.?\s+");
    let low = text.to_lowercase();
    let low = low.trim_matches(|c| c == ' ' || c == '.' || c == ':');
    let mut low = A.replace(low, "").into_owned();
    if clen(&low) > 3 {
        low = B.replace(&low, "").into_owned();
    }
    SPECIAL_SECTIONS.contains(&low.as_str())
}

// ── 문단 이어 붙이기 ──

re!(TERMINAL_RE, r#"[.?!:;。]\s*(["'”’)\]]*)\s*$"#);
const FLOAT_START: &[&str] = &["![", "|", ">", "<img", "<figure", "<table", "$$", ":::"];
re!(CAPTION_RE, r"(?i)^\**\s*(Table|Figure|Fig\.|Algorithm)\s*[A-Z]?\d+");
re!(LIST_RE, r"^\s*([-*+]|\d+[.)])\s+");

/// 빈 줄로 블록을 나누되 코드/수식 블록 안의 빈 줄은 무시
fn split_blocks(md: &str) -> Vec<String> {
    let (mut blocks, mut cur, mut in_fence, mut in_math) = (Vec::new(), Vec::<&str>::new(), false, false);
    for ln in splitlines(md) {
        let s = strip(ln);
        if FENCE_RE.is_match(s) {
            in_fence = !in_fence;
        } else if !in_fence && s.matches("$$").count() % 2 == 1 {
            in_math = !in_math;
        }
        if s.is_empty() && !in_fence && !in_math {
            if !cur.is_empty() {
                blocks.push(cur.join("\n"));
                cur.clear();
            }
        } else {
            cur.push(ln);
        }
    }
    if !cur.is_empty() {
        blocks.push(cur.join("\n"));
    }
    blocks
}

/// 마크업을 걷어낸 비교용 텍스트
fn plain(b: &str) -> String {
    re!(TAG, r"</?\w+[^>]*>");
    re!(MARK, r"[*_`]");
    re!(WS, r"\s+");
    let t = TAG.replace_all(b, "");
    let t = MARK.replace_all(&t, "");
    strip(&WS.replace_all(&t, " ")).to_string()
}

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    Heading,
    Float,
    Text,
    List,
}

fn kind(b: &str) -> Kind {
    re!(IMG, r"!\[(?:\\.|[^\]])*\]\([^)]*\)(\{[^}]*\})?");
    let s = lstrip(b);
    if CAPTION_RE.is_match(s.trim_start_matches(['#', ' '])) {
        return Kind::Float; // "## Table 10: ..." 처럼 제목으로 잘못 잡힌 캡션
    }
    if s.starts_with('#') {
        return Kind::Heading;
    }
    if s.starts_with("```") || s.starts_with("~~~") {
        return Kind::Float;
    }
    if s.starts_with("![") && !strip(&IMG.replace_all(s, "")).is_empty() {
        return Kind::Text; // 문장 속 수식 그림으로 시작하는 문단
    }
    if FLOAT_START.iter().any(|p| s.starts_with(p)) || CAPTION_RE.is_match(s) {
        return Kind::Float;
    }
    if LIST_RE.is_match(s) {
        return Kind::List;
    }
    Kind::Text
}

/// 문장 중간에 오는 수식: 문단을 합칠 때 뒤로 옮기지 않고 그 자리에 둠
fn is_display_math(b: &str) -> bool {
    let s = lstrip(b);
    ["$$", "::: eq", "::: code", "```", "~~~"].iter().any(|p| s.starts_with(p))
}

fn needs_continuation(a: &str) -> bool {
    re!(TAIL, r"(\[\d+(,\s*\d+)*\]|\d+)$"); // 끝의 각주 번호 무시
    let t = plain(a);
    let t = TAIL.replace(&t, "");
    let t = rstrip(&t);
    if t.ends_with('-') {
        return true;
    }
    if TERMINAL_RE.is_match(t) {
        return false;
    }
    clen(t) > 60 // 짧은 줄(굵은 소제목 등)은 그대로 둠
}

fn join(a: &str, b: &str) -> String {
    let (a, b) = (rstrip(a), lstrip(b));
    if let Some(body) = a.strip_suffix('-') {
        let start = body.char_indices().rev().find(|(_, c)| isspace(*c)).map(|(i, c)| i + c.len_utf8()).unwrap_or(0);
        let frag = &body[start..];
        if !frag.is_empty() && b.chars().next().is_some_and(|c| c.is_lowercase()) {
            if frag.contains('-') {
                return format!("{a}{b}"); // state-of-the- + art → 하이픈 유지
            }
            return format!("{body}{b}"); // infor- + mation → information
        }
    }
    format!("{a} {b}")
}

// ── 웹소설식 나누기 ──

const ABBREV: &[&str] = &[
    "al", "e.g", "i.e", "fig", "figs", "eq", "eqs", "sec", "secs", "tab", "vs",
    "cf", "etc", "approx", "dr", "mr", "ms", "no", "nos", "resp", "inc", "ref",
    "refs", "ch", "vol", "pp", "p", "eqn", "thm", "def", "lem", "prop", "alg",
    "appx", "e.g.", "i.e.", "u.s", "st", "jr", "sr", "et",
];

/// text 끝의 ([A-Za-z][A-Za-z.]*)$
fn last_word(t: &[char]) -> String {
    let mut p = t.len();
    while p > 0 && (t[p - 1].is_ascii_alphabetic() || t[p - 1] == '.') {
        p -= 1;
    }
    while p < t.len() && t[p] == '.' {
        p += 1;
    }
    t[p..].iter().collect()
}

/// 수식($...$), 괄호, 굵은 글씨, 약어(et al., e.g., Fig.), 숫자(3.5) 안에서는 자르지 않음
pub fn split_sentences(text: &str) -> Vec<String> {
    let t: Vec<char> = text.chars().collect();
    let n = t.len();
    let mut sents = Vec::new();
    let (mut start, mut depth, mut in_math, mut in_code) = (0usize, 0i32, false, false);
    let mut i = 0;
    while i < n {
        let c = t[i];
        if c == '\\' {
            i += 2;
            continue;
        }
        if c == '`' {
            in_code = !in_code;
        } else if c == '$' && !in_code {
            in_math = !in_math;
        } else if !(in_math || in_code) {
            if c == '(' || c == '[' {
                depth += 1;
            } else if c == ')' || c == ']' {
                depth = (depth - 1).max(0);
            } else if ".?!".contains(c) && depth == 0 {
                let mut j = i + 1;
                while j < n && "\"'”’*_".contains(t[j]) {
                    j += 1;
                }
                let mut k = j;
                while k < n && t[k] == ' ' {
                    k += 1;
                }
                if k > j && k < n {
                    let nxt = t[k];
                    let word = last_word(&t[start..i]).to_lowercase();
                    let abbrev = c == '.'
                        && (ABBREV.contains(&word.trim_end_matches('.'))
                            || (clen(&word) == 1 && t[i - 1].is_uppercase()));
                    let starts_ok = nxt.is_uppercase() || nxt.is_numeric() || "\"“($*_[".contains(nxt);
                    let seg: String = t[start..j].iter().collect();
                    let bold_open = seg.matches("**").count() % 2 == 1;
                    if starts_ok && !abbrev && !bold_open {
                        sents.push(strip(&seg).to_string());
                        start = k;
                        i = k;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    let tail: String = t[start.min(n)..].iter().collect();
    let tail = strip(&tail);
    if !tail.is_empty() {
        sents.push(tail.to_string());
    }
    sents
}

pub fn chunk_paragraph(text: &str, max_chars: usize) -> Vec<String> {
    if max_chars == 0 || clen(text) <= max_chars {
        return vec![text.to_string()];
    }
    let mut chunks: Vec<String> = Vec::new();
    let (mut cur, mut count) = (String::new(), 0);
    for s in split_sentences(text) {
        let (lc, ls) = (clen(&cur), clen(&s));
        if cur.is_empty() {
            cur = s;
            count = 1;
        } else if (lc + 1 + ls <= max_chars && count < 3) || (ls < 80 && (lc + ls) as f64 <= max_chars as f64 * 1.4) {
            cur = format!("{cur} {s}");
            count += 1;
        } else {
            chunks.push(std::mem::replace(&mut cur, s));
            count = 1;
        }
    }
    if !cur.is_empty() {
        // 끝에 아주 짧은 덩어리가 남으면 앞에 붙임
        if !chunks.is_empty() && clen(&cur) < 60 {
            let last = chunks.last_mut().unwrap();
            last.push(' ');
            last.push_str(&cur);
        } else {
            chunks.push(cur);
        }
    }
    chunks
}

const REFS_NAMES: &[&str] = &["references", "bibliography", "reference", "works cited", "literature cited"];

fn is_refs_heading(b: &str) -> bool {
    re!(ID, r"\s*\{#[^}]*\}\s*$"); // add_links가 붙인 {#sec-11}
    re!(NUM, r"^[0-9ivx]+\.?\s+");
    let t = ID.replace(strip(b), "");
    let t = plain(t.trim_start_matches(['#', ' '])).to_lowercase();
    let t = t.trim_matches([' ', '.', ':']);
    REFS_NAMES.contains(&NUM.replace(t, "").as_ref())
}

fn tidy_hyphen_space(s: &str) -> String {
    // re.sub(r"(?<=[A-Za-z0-9])- (?=[a-z0-9_])", "-", s)
    let c: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < c.len() {
        if c[i] == '-'
            && i > 0
            && c[i - 1].is_ascii_alphanumeric()
            && i + 2 < c.len()
            && c[i + 1] == ' '
            && (c[i + 2].is_ascii_lowercase() || c[i + 2].is_ascii_digit() || c[i + 2] == '_')
        {
            out.push('-');
            i += 2;
            continue;
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

pub fn stitch_paragraphs(md: &str) -> String {
    re!(DIGITS, r"\d+");
    re!(ARXIV, r"^\s*arXiv:\d{4}\.\d{4,5}(v\d+)?.*$");
    re!(PAGENO, r"(?i)^(page\s*)?\d{1,3}(\s*(of|/)\s*\d{1,3})?$");
    re!(BR, r"<br\s*/?>");
    let blocks = split_blocks(md);

    // 1) 반복되는 머리말/꼬리말 제거
    let norm = |b: &str| DIGITS.replace_all(&plain(b), "#").to_lowercase();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for b in &blocks {
        if kind(b) == Kind::Text && !strip(b).contains('\n') {
            *counts.entry(norm(b)).or_default() += 1;
        }
    }
    let running: HashSet<String> =
        counts.into_iter().filter(|(k, v)| *v >= 3 && (5..=150).contains(&clen(k))).map(|(k, _)| k).collect();
    let blocks: Vec<String> = blocks
        .into_iter()
        .filter(|b| {
            let p = plain(b);
            !(kind(b) == Kind::Text && running.contains(&norm(b))) && !ARXIV.is_match(&p) && !PAGENO.is_match(&p)
        })
        .collect();

    // 2) 문단 안의 강제 줄바꿈과 "top- k" 같은 끊김 정리
    let blocks: Vec<String> = blocks
        .into_iter()
        .map(|b| {
            if kind(&b) != Kind::Text {
                return b;
            }
            let b = BR.replace_all(&b, " ");
            let lines: Vec<&str> = splitlines(&b).into_iter().map(strip).collect();
            let mut out = lines.first().map(|s| s.to_string()).unwrap_or_default();
            for ln in &lines[1.min(lines.len())..] {
                out = join(&out, ln);
            }
            tidy_hyphen_space(&out)
        })
        .collect();

    // 3) 페이지·단 경계에서 잘린 문단 합치기 (사이에 낀 그림·표·각주는 문단 뒤로)
    let n = blocks.len();
    let mut res: Vec<String> = Vec::new();
    let (mut i, mut in_refs) = (0, false);
    while i < n {
        let b = &blocks[i];
        let kb = kind(b);
        if kb == Kind::Heading {
            in_refs = is_refs_heading(b);
        }
        if kb != Kind::Text || in_refs {
            res.push(b.clone());
            i += 1;
            continue;
        }
        let (mut cur, mut floats, mut j) = (b.clone(), Vec::new(), i + 1);
        while needs_continuation(&cur) {
            let (mut k, mut fl) = (j, Vec::new());
            while k < n && kind(&blocks[k]) == Kind::Float && fl.len() < 15 && !is_display_math(&blocks[k]) {
                fl.push(blocks[k].clone());
                k += 1;
            }
            if k < n && kind(&blocks[k]) == Kind::Text && !lstrip(&blocks[k]).starts_with("**") {
                cur = join(&cur, &blocks[k]);
                floats.extend(fl);
                j = k + 1;
            } else {
                break;
            }
        }
        res.push(cur);
        res.extend(floats);
        i = j;
    }

    // 4) 웹소설처럼 짧은 덩어리로 나누기
    let mut chunked = Vec::new();
    let mut in_refs = false;
    for b in res {
        let kb = kind(&b);
        if kb == Kind::Heading {
            in_refs = is_refs_heading(&b);
        }
        if kb == Kind::Text && !strip(&b).contains('\n') && !in_refs {
            chunked.extend(chunk_paragraph(strip(&b), CHUNK_CHARS));
        } else {
            chunked.push(b);
        }
    }
    chunked.join("\n\n") + "\n"
}

// ── 하이퍼링크: 그림·표·절 참조, 인용 → 참고문헌, 맨 URL ──

re!(
    PROTECT_RE,
    r"(?s)(\$\$.*?\$\$|\$[^$\n]+\$|`[^`]*`|!?\[[^\]]*\]\([^)]*\)|\[[^\]]*\]\{[^}]*\}|<[^>]+>|https?://\S+)"
);
const NAME: &str = r"[A-ZÀ-ÖØ-ÞĀ-Ž][A-Za-zÀ-ÖØ-öø-ž'’\-]+";
static NAME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(NAME).unwrap());
static CITE_RE: LazyLock<FRegex> = LazyLock::new(|| {
    FRegex::new(&format!(
        r"(?P<name>{NAME})(?P<mid>(?:\s+et\s+al\.?|\s+(?:&|and)\s+{NAME})?)(?P<sep>,?\s*\(?)(?P<year>(?:19|20)\d{{2}}[a-z]?)(?![\d])"
    ))
    .unwrap()
});
fre!(YEAR_RE, r"(?<![\d.:/])((?:19|20)\d{2}[a-z]?)(?![\d]|\.\d)");
re!(FIGREF_RE, r"\b(?P<word>Tables?|Tab\.|Figures?|Figs?\.|Algorithms?|Alg\.)\s*(?P<num>[A-Z]?\d+[a-z]?)\b");
fre!(
    SECREF_RE,
    r"(?P<word>\bSections?|\bSecs?\.|§|\bAppendix|\bAppendices|\bApp\.)\s*(?P<num>[IVX]{1,5}(?:-[A-H])?(?![\w-])|(?:[A-Z]|\d+)(?:\.\d+)*)\b"
);
fre!(NUMCITE_RE, r"(?<![\w\]])\\?\[(\d{1,3}(?:\s*[,–-]\s*\d{1,3})*)\\?\](?![(\[{])");
re!(LABELCITE_RE, r"\\\[([A-Z][^\[\]\n]{1,160}?)\\\]");

fn label_key(t: &str) -> String {
    re!(WS, r"\s+");
    strip(&WS.replace_all(&t.replace('\\', ""), " ")).to_lowercase()
}

fn fig_key(word: &str) -> &'static str {
    let w = word.to_lowercase();
    if w.starts_with("tab") {
        "tab"
    } else if w.starts_with("alg") {
        "alg"
    } else {
        "fig"
    }
}

/// 보호 구역(수식, 코드, 이미 만든 링크, URL) 밖의 글자에만 fn 적용
fn subst_outside(text: &str, f: impl Fn(&str) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for m in PROTECT_RE.find_iter(text) {
        out += &f(&text[last..m.start()]);
        out += m.as_str();
        last = m.end();
    }
    out += &f(&text[last..]);
    out
}

/// char 기준 슬라이스 s[a..b] (a, b는 바이트 위치 a에서 시작해 b까지 char로 센 끝)
fn byte_plus_chars(s: &str, byte: usize, nchars: usize) -> usize {
    let mut p = byte;
    for c in s[byte..].chars().take(nchars) {
        p += c.len_utf8();
    }
    p
}

pub fn add_links(md: &str) -> String {
    re!(HEAD, r"^(#+)\s+(.*)$");
    re!(PAT_REFS, r"^((?:[A-Z]|\d+)(?:\.\d+)*)\.?\s+\S");
    re!(PAT_NUM, r"^(\d+(?:\.\d+)*)\.?\s+\S");
    re!(ROMAN, r"^([IVX]{1,5})\.\s+\S");
    re!(SUB, r"^([A-H])\.\s+\S");
    re!(CAPNUM, r"([A-Z]?\d+)");
    re!(LONEIMG, r"^!\[[^\]]*\]\([^)]*\)$");
    re!(RNUM, r"^\\?\[(\d{1,3})\\?\]");
    re!(RLAB, r"^\\?\[([A-Z][^\[\]\\]{1,40}?)\\?\]");
    re!(AUTHSPLIT, r",| and | & ");
    re!(D13, r"\d{1,3}");
    fre!(LABSPLIT, r"(\s*;\s*|\s*,\s*(?=[A-Z]))");

    let mut blocks = split_blocks(md);
    let mut sec_ids: HashMap<String, String> = HashMap::new();
    let mut cap_ids: HashMap<(&'static str, String), String> = HashMap::new();
    let mut ref_num: HashMap<String, String> = HashMap::new();
    let mut ref_ay: HashMap<(String, String), String> = HashMap::new();
    let mut ref_label: HashMap<String, String> = HashMap::new();
    let mut after_refs = false;

    // 1) 절 제목에 번호 id 달기
    let mut roman: Option<String> = None;
    for i in 0..blocks.len() {
        let b = &blocks[i];
        if kind(b) != Kind::Heading || b.contains('{') {
            continue;
        }
        let Some(m) = HEAD.captures(strip(b)) else { continue };
        let (hashes, text) = (m[1].to_string(), m[2].to_string());
        if is_refs_heading(b) {
            after_refs = true;
        }
        let pt = plain(&text);
        let r = if after_refs { None } else { ROMAN.captures(&pt) };
        let sub = if after_refs || roman.is_none() { None } else { SUB.captures(&pt) };
        let key = if let Some(r) = r {
            roman = Some(r[1].to_string());
            Some(r[1].to_string())
        } else if let Some(sub) = sub {
            Some(format!("{}-{}", roman.as_ref().unwrap(), &sub[1]))
        } else {
            let pat = if after_refs { &*PAT_REFS } else { &*PAT_NUM };
            pat.captures(&pt).map(|n| n[1].to_string())
        };
        if let Some(key) = key {
            if !sec_ids.contains_key(&key) {
                let sid = format!("sec-{}", key.replace('.', "-"));
                blocks[i] = format!("{hashes} {text} {{#{sid}}}");
                sec_ids.insert(key, sid);
            }
        }
    }

    // 2) 그림·표 캡션에 id 달기
    for i in 0..blocks.len() {
        let pb = plain(lstrip(&blocks[i]).trim_start_matches('#'));
        let Some(m) = CAPTION_RE.captures(&pb) else { continue };
        let g1 = m.get(1).unwrap();
        let end = byte_plus_chars(&pb, m.get(0).unwrap().end(), 3);
        let Some(num) = CAPNUM.captures(&pb[g1.start()..end]) else { continue };
        let key = (fig_key(g1.as_str()), num[1].to_string());
        if cap_ids.contains_key(&key) {
            continue;
        }
        let cid = format!("{}-{}", key.0, key.1);
        let is_fig = key.0 == "fig";
        cap_ids.insert(key, cid.clone());
        let prev = if i > 0 { strip(&blocks[i - 1]).to_string() } else { String::new() };
        if is_fig && LONEIMG.is_match(&prev) {
            blocks[i - 1] = format!("{prev}{{#{cid}}}"); // 그림 자체로 이동
        } else {
            let body = lstrip(lstrip(&blocks[i]).trim_start_matches('#')).to_string();
            blocks[i] = format!("[]{{#{cid}}}{body}");
        }
    }

    // 3) 참고문헌 항목에 id 달기
    let (mut in_refs, mut k) = (false, 0);
    for i in 0..blocks.len() {
        let b = blocks[i].clone();
        let kb = kind(&b);
        if kb == Kind::Heading {
            in_refs = is_refs_heading(&b);
            continue;
        }
        if !in_refs || !(kb == Kind::Text || kb == Kind::List) {
            continue;
        }
        let body = LIST_RE.replacen(strip(&b), 1, "").into_owned();
        let pl = plain(&body);
        if clen(&pl) < 15 {
            continue;
        }
        let num = RNUM.captures(&pl);
        let lab = if num.is_some() { None } else { RLAB.captures(&pl) };
        k += 1;
        let rid = match &num {
            Some(n) => format!("ref-{}", &n[1]),
            None => format!("ref-{k}"),
        };
        if let Some(n) = &num {
            ref_num.insert(n[1].to_string(), rid.clone());
        }
        if let Some(l) = &lab {
            ref_label.entry(label_key(&l[1])).or_insert_with(|| rid.clone()); // 옛 ACM식 꼬리표 [Bershad 93]
        }
        let years: Vec<String> =
            YEAR_RE.captures_iter(&pl).filter_map(|c| c.ok()).map(|c| c[1].to_string()).collect();
        if let Some(y) = years.last() {
            let first_author = match AUTHSPLIT.find(&pl) {
                Some(m) => &pl[..m.start()],
                None => &pl[..],
            };
            let words: Vec<&str> = NAME_RE.find_iter(first_author).map(|m| m.as_str()).collect();
            if !words.is_empty() {
                for w in [words[0], words[words.len() - 1]] {
                    let wl = w.to_lowercase();
                    ref_ay.entry((wl.clone(), y.clone())).or_insert_with(|| rid.clone());
                    ref_ay.entry((wl, y.trim_end_matches(|c| ('a'..='h').contains(&c)).to_string()))
                        .or_insert_with(|| rid.clone());
                }
            }
        }
        let lead = &b[..b.len() - lstrip(&b).len()];
        let lm = LIST_RE.find(strip(&b)).map(|m| m.as_str()).unwrap_or("");
        blocks[i] = format!("{lead}{lm}[]{{#{rid}}}{body}");
    }

    // 4) 본문에서 참조를 링크로
    let link_text = |t: &str| -> String {
        let mut t = t.to_string();
        if !ref_label.is_empty() {
            t = subst_outside(&t, |x| {
                LABELCITE_RE
                    .replace_all(x, |m: &regex::Captures| {
                        let inner = &m[1];
                        // re.split(r"(\s*;\s*|\s*,\s*(?=[A-Z]))", inner): 구분자도 남김
                        let mut parts: Vec<&str> = Vec::new();
                        let mut last = 0;
                        for s in LABSPLIT.find_iter(inner).filter_map(|r| r.ok()) {
                            parts.push(&inner[last..s.start()]);
                            parts.push(s.as_str());
                            last = s.end();
                        }
                        parts.push(&inner[last..]);
                        let (mut out, mut hit) = (String::new(), false);
                        for p in parts {
                            let rid = if p.trim_matches([' ', ';', ',']).is_empty() {
                                None
                            } else {
                                ref_label.get(&label_key(p))
                            };
                            match rid {
                                Some(r) => {
                                    out += &format!("[{p}](#{r})");
                                    hit = true;
                                }
                                None => out += p,
                            }
                        }
                        if hit { format!("\\[{out}\\]") } else { m[0].to_string() }
                    })
                    .into_owned()
            });
        }
        t = subst_outside(&t, |x| {
            FIGREF_RE
                .replace_all(x, |m: &regex::Captures| match cap_ids.get(&(fig_key(&m["word"]), m["num"].to_string())) {
                    Some(cid) => format!("[{}](#{cid})", &m[0]),
                    None => m[0].to_string(),
                })
                .into_owned()
        });
        t = subst_outside(&t, |x| {
            fsub(&SECREF_RE, x, |m| match sec_ids.get(&m["num"]) {
                Some(sid) => format!("[{}](#{sid})", &m[0]),
                None => m[0].to_string(),
            })
        });
        if !ref_num.is_empty() {
            t = subst_outside(&t, |x| {
                fsub(&NUMCITE_RE, x, |m| {
                    let g = &m[1];
                    let inner = D13.replace_all(g, |x: &regex::Captures| match ref_num.get(&x[0]) {
                        Some(r) => format!("[{}](#{r})", &x[0]),
                        None => x[0].to_string(),
                    });
                    if inner != g { format!("\\[{inner}\\]") } else { m[0].to_string() }
                })
            });
        }
        if !ref_ay.is_empty() {
            t = subst_outside(&t, |x| {
                fsub(&CITE_RE, x, |m| {
                    let (name, mid, sep, year) = (&m["name"], &m["mid"], &m["sep"], &m["year"]);
                    let nl = name.to_lowercase();
                    let rid = ref_ay.get(&(nl.clone(), year.to_string())).or_else(|| {
                        ref_ay.get(&(nl, year.trim_end_matches(|c| ('a'..='h').contains(&c)).to_string()))
                    });
                    match rid {
                        None => m[0].to_string(),
                        Some(r) if sep.contains('(') => format!("[{name}{mid}](#{r}){sep}[{year}](#{r})"),
                        Some(r) => format!("[{name}{mid}{sep}{year}](#{r})"),
                    }
                })
            });
        }
        t
    };

    let mut in_refs = false;
    for i in 0..blocks.len() {
        let kb = kind(&blocks[i]);
        if kb == Kind::Heading {
            in_refs = is_refs_heading(&blocks[i]);
            continue;
        }
        let ls = lstrip(&blocks[i]);
        if in_refs || kb == Kind::Heading || ["```", "|", "$$", "!"].iter().any(|p| ls.starts_with(p)) {
            continue;
        }
        blocks[i] = link_text(&blocks[i]);
    }
    blocks.join("\n\n") + "\n"
}

/// 잡음 제거 + 제목 수준 정규화. (정리된 md, 추정 제목)
pub fn clean_markdown(md: &str, fallback_title: &str) -> (String, Option<String>) {
    re!(COMMENT, r"(?s)<!--.*?-->");
    re!(PAGE_SPAN, r#"<span id="page-[^"]*"></span>"#);
    re!(EMPTY_SPAN, r"<span[^>]*>\s*</span>");
    re!(BR, r"<br\s*/?>");
    re!(U, r"</?u>");
    re!(PAGENUM, r"^\d{1,3}$");
    re!(BOLDLINE, r"^\*\*(.+?)\*\*\.?$");
    re!(NL3, r"\n{3,}");
    let md = COMMENT.replace_all(md, "");
    let md = PAGE_SPAN.replace_all(&md, "");
    let md = EMPTY_SPAN.replace_all(&md, "");
    let md = BR.replace_all(&md, " ");
    let md = U.replace_all(&md, "");

    let mut out: Vec<String> = Vec::new();
    let (mut in_fence, mut in_math) = (false, false);
    for ln in splitlines(&md) {
        let s = strip(ln);
        if FENCE_RE.is_match(s) {
            in_fence = !in_fence;
        }
        if !in_fence && s.matches("$$").count() % 2 == 1 {
            in_math = !in_math;
        }
        let mut ln = ln.to_string();
        if !in_fence && !in_math {
            if PAGENUM.is_match(s) {
                continue; // 페이지 번호만 있는 줄
            }
            if let Some(m) = BOLDLINE.captures(s) {
                if looks_like_section(&m[1]) {
                    ln = format!("## {}", &m[1]); // "**Abstract**" → 제목
                }
            }
        }
        out.push(ln);
    }

    let stitched = stitch_paragraphs(&out.join("\n"));
    let mut out: Vec<String> = splitlines(&stitched).into_iter().map(String::from).collect();

    // 제목(heading) 수집
    let mut heads: Vec<(usize, usize, String)> = Vec::new();
    let mut in_fence = false;
    for i in 0..out.len() {
        if FENCE_RE.is_match(strip(&out[i])) {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some(m) = HEADING_RE.captures(&out[i]) {
            let text = clean_heading_text(&m[2]);
            let lv = m[1].len();
            if text.is_empty() {
                out[i] = String::new();
                continue;
            }
            heads.push((i, lv, text));
        }
    }

    let mut title = None;
    if !heads.is_empty() {
        // 첫 제목이 그 수준에서 유일하면 논문 제목으로 봄
        let first = heads[0].clone();
        let same = heads.iter().filter(|h| h.1 == first.1).count();
        if same == 1 && heads.len() > 1 && !looks_like_section(&first.2) {
            title = Some(first.2.clone());
            out[first.0] = String::new();
            heads.remove(0);
        }
    }
    if !heads.is_empty() {
        // 챕터 수준 = 2번 이상 등장하는 가장 높은 수준
        let mut levels: Vec<usize> = heads.iter().map(|h| h.1).collect::<HashSet<_>>().into_iter().collect();
        levels.sort();
        let chapter = levels.iter().copied().find(|lv| heads.iter().filter(|h| h.1 == *lv).count() >= 2).unwrap_or(levels[0]);
        for h in &heads {
            let nl = (h.1 as i64 - chapter as i64 + 1).max(1) as usize + 1;
            out[h.0] = format!("{} {}", "#".repeat(nl.min(6)), h.2);
        }
    }

    // 첫 챕터 = 큰 논문 제목 + 저자(작게) + 초록
    let first_idx = heads.first().map(|h| h.0).unwrap_or(out.len());
    let front = strip(&out[..first_idx].join("\n")).to_string();
    let mut rest: Vec<String> = out[first_idx..].to_vec();
    if let Some(h) = heads.first() {
        if h.2.to_lowercase().trim_matches([' ', '.', ':']) == "abstract" {
            rest[0] = "## Abstract".into();
        }
    }
    let shown = title.clone().unwrap_or_else(|| fallback_title.to_string()).replace('{', "(").replace('}', ")");
    let mut res = vec![format!("# {shown} {{.paper-title}}"), String::new()];
    if !front.is_empty() {
        res.extend(["::: authors".to_string(), front, ":::".into(), String::new()]);
    }
    res.extend(rest);

    let cleaned = add_links(&res.join("\n"));
    let cleaned = NL3.replace_all(&cleaned, "\n\n");
    (strip(&cleaned).to_string() + "\n", title)
}
