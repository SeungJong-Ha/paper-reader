//! PDF 읽기 층: PyMuPDF `rawdict`(쪽 → 덩어리 → 줄 → span → 글자)에 해당하는 구조를 만든다.
//! 글자는 pdf_oxide, 그림 영역·잘라 그리기는 hayro (둘 다 순수 Rust, 통신 없음).
//! 좌표는 PyMuPDF와 같게: 쪽 왼쪽 위가 원점, y는 아래로 커짐, 단위 pt.
use hayro::hayro_interpret::{
    ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache, TransformExt, font::GlyphRun,
    InterpreterSettings, SoftMask, BlendMode, interpret_page,
};
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::{Affine, BezPath, Point, Rect as KRect, Shape};
use hayro::vello_cpu::{Pixmap, color::AlphaColor, color::Srgb};
use hayro::{RenderCache, RenderSettings, render_into};
use hayro::vello_cpu::RenderContext;
use std::sync::LazyLock;
use regex::Regex;

// ───────────────────────── 사각형 ─────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct R { pub x0: f64, pub y0: f64, pub x1: f64, pub y1: f64 }

impl R {
    pub fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> R { R { x0, y0, x1, y1 } }
    pub fn w(&self) -> f64 { self.x1 - self.x0 }
    pub fn h(&self) -> f64 { self.y1 - self.y0 }
    pub fn is_empty(&self) -> bool { self.x0 >= self.x1 || self.y0 >= self.y1 }
    pub fn area(&self) -> f64 { if self.is_empty() { 0.0 } else { self.w() * self.h() } }
    /// PyMuPDF `a | b`
    pub fn or(&self, o: &R) -> R {
        R::new(self.x0.min(o.x0), self.y0.min(o.y0), self.x1.max(o.x1), self.y1.max(o.y1))
    }
    /// PyMuPDF `a & b` (겹치지 않으면 빈 사각형)
    pub fn and(&self, o: &R) -> R {
        let r = R::new(self.x0.max(o.x0), self.y0.max(o.y0), self.x1.min(o.x1), self.y1.min(o.y1));
        if r.is_empty() { R::default() } else { r }
    }
    pub fn intersects(&self, o: &R) -> bool { !self.is_empty() && !o.is_empty() && !self.and(o).is_empty() }
    /// PyMuPDF `a in b` (a가 b 안에 들어감)
    pub fn inside(&self, o: &R) -> bool {
        self.x0 >= o.x0 && self.y0 >= o.y0 && self.x1 <= o.x1 && self.y1 <= o.y1
    }
}

pub fn overlap_x(a: &R, b: &R) -> f64 { (a.x1.min(b.x1) - a.x0.max(b.x0)).max(0.0) }

// ───────────────────────── 글꼴 규칙 ─────────────────────────

fn re(p: &str) -> Regex { Regex::new(p).unwrap() }
pub static MATH_FONT_RE: LazyLock<Regex> = LazyLock::new(|| re(concat!(
    r"(?i)CMMI|CMSY|CMEX|CMBSY|MSBM|MSAM|EUFM|EUSM|EUEX|RSFS|Math|txmi|txsy|txex|txsys|rtxmi|rtxsy|",
    r"NewTX|ntxmi|ntxsy|ntxex|ntxsym|MTMI|MTSY|MTEX|stmary|wasy|esint|bbm|dsrom|Symbol|STIX|",
    r"lcmss|zxxrl|mathx|LMMath|BBold")));
pub static MATH_ITALIC_RE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)CMMI|txmi|rtxmi|ntxmi|NewTXMI|MTMI|MathItalic|LMMathItalic"));
pub static BOLD_RE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)Bold|CMBX|Semibold|SemiBold|Medi|Black|Heavy|\bBX|-B\b|Demi"));
pub static ITALIC_RE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)Italic|Oblique|CMTI|CMSL|-It\b|Ital|-Slant"));
pub static MONO_RE: LazyLock<Regex> = LazyLock::new(|| re(
    r"(?i)Mono|CMTT|CMITT|Courier|Inconsolata|Consol|Menlo|xb?tt|SFTT|lmtt|beramono|FiraCode|SourceCode"));

// ───────────────────────── 글자·span·줄 ─────────────────────────

#[derive(Clone, Debug)]
pub struct Ch { pub c: char, pub bbox: R }

#[derive(Clone, Debug)]
pub struct Span {
    pub text: String,
    pub chars: Vec<Ch>,
    pub bbox: R,
    pub font: String,
    pub size: f64,
    pub origin: (f64, f64),
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
    pub mathit: bool,
    pub ismath: bool,
}

impl Span {
    pub fn recompute(&mut self) {
        self.text = self.chars.iter().map(|c| c.c).collect();
        if let Some(f) = self.chars.first() {
            let mut r = f.bbox;
            for c in &self.chars[1..] { r = r.or(&c.bbox); }
            self.bbox = r;
        }
    }
}

#[derive(Clone, Debug)]
pub struct Line { pub bbox: R, pub spans: Vec<Span>, pub grp: Option<(usize, char)> }

impl Line {
    pub fn text(&self) -> String { self.spans.iter().map(|s| s.text.as_str()).collect() }
}

/// 한 글자 (pdf_oxide에서 읽은 것을 쪽 좌표로 바꾼 것)
#[derive(Clone, Debug)]
struct G {
    c: char, bbox: R, ox: f64, oy: f64, font: String, size: f64,
    bold: bool, italic: bool, mono: bool,
    /// 폭 표(/Widths) 없는 글꼴 (옛 스캔본 OCR 글자 층)
    nw: bool,
}

fn base_font(name: &str) -> String {
    // 부분 글꼴 접두어 ABCDEF+ 제거 (PyMuPDF도 span["font"]에 접두어 없이 줌)
    match name.split_once('+') { Some((p, rest)) if p.len() == 6 => rest.to_string(), _ => name.to_string() }
}

/// PDF 한 개: 글자(pdf_oxide)와 그리기(hayro)를 같이 들고 있음
pub struct Doc {
    ox: pdf_oxide::PdfDocument,
    pdf: Pdf,
}

pub struct PageInfo { pub rect: R, pub tf: Affine }

impl Doc {
    pub fn open(data: &[u8]) -> Result<Doc, String> {
        let ox = pdf_oxide::PdfDocument::from_bytes(data.to_vec()).map_err(|e| format!("PDF를 열지 못했어요: {e}"))?;
        let pdf = Pdf::new(data.to_vec()).map_err(|_| "PDF를 열지 못했어요".to_string())?;
        Ok(Doc { ox, pdf })
    }
    pub fn page_count(&self) -> usize { self.pdf.pages().len() }
    pub fn page(&self, i: usize) -> &Page<'_> { &self.pdf.pages()[i] }
    pub fn info(&self, i: usize) -> PageInfo {
        let p = self.page(i);
        let (w, h) = p.render_dimensions();
        PageInfo { rect: R::new(0.0, 0.0, w as f64, h as f64), tf: p.initial_transform(true).to_kurbo() }
    }

    fn glyphs(&self, i: usize) -> Vec<G> {
        let tf = self.info(i).tf;
        let styles = font_styles(self.page(i));
        let (chars, filled) = self.content_chars(i);
        // 폭 표 없는 글꼴 중 pdf_oxide에 폭을 채워 주지 못한 것(그림 묶음 안 글꼴):
        // 한 번의 문자열 그리기 안에서 이어지는 글자들의 위치를 표준 글꼴 폭으로 다시 계산
        let mut xs: Vec<(f32, f32)> = Vec::with_capacity(chars.len());   // (고친 origin_x, 고친 폭)
        for (k, c) in chars.iter().enumerate() {
            let font = base_font(&c.font_name);
            let st = styles.get(&font).copied().unwrap_or_default();
            if !st.nowidth || filled.contains(&font) { xs.push((c.origin_x, c.bbox.width)); continue; }
            let w = |c: &pdf_oxide::layout::TextChar, st: &FontStyle| {
                let tw = crate::stdwidths::width(&font, st.bold || BOLD_RE.is_match(&font), ITALIC_RE.is_match(&font) || font.contains(",Italic") || font.contains("BoldItalic"), c.char)
                    .unwrap_or(st.dw);
                c.advance_width * tw / st.dw
            };
            let mut nx = c.origin_x;
            if k > 0 {
                let p = &chars[k - 1];
                let delta = c.origin_x - p.origin_x;
                if p.font_name == c.font_name && (p.origin_y - c.origin_y).abs() < 0.01 && delta > 0.0
                    && (delta - p.advance_width).abs() < 0.15 * c.font_size {
                    let pst = styles.get(&base_font(&p.font_name)).copied().unwrap_or_default();
                    nx = xs[k - 1].0 + (delta - p.advance_width) + w(p, &pst);
                }
            }
            xs.push((nx, w(c, &st)));
        }
        let mut out = Vec::with_capacity(chars.len());
        for (k, c) in chars.iter().enumerate() {
            let (fx, fw) = xs[k];
            if c.font_size < 1.0 { continue; }                  // 크기 0 숨은 글자 (LaTeX 도식 도구)
            let rot = c.rotation_degrees.rem_euclid(360.0);
            if rot > 1.0 && rot < 359.0 { continue; }          // 세로 글자 (arXiv 스탬프 등)
            let size = c.font_size as f64;
            // PyMuPDF처럼 글꼴 ascender/descender를 합이 1이 되게 맞춰 글자 상자를 만듦
            let (mut asc, mut desc) = (c.ascent as f64, c.descent as f64);
            if !(asc > 0.0) || asc - desc <= 0.0 { asc = 0.8 * size; desc = -0.2 * size; }
            let k = asc - desc;
            let (a, d) = (asc / k, desc / k);
            let shift = (fx - c.origin_x) as f64;
            let o = tf * Point::new(fx as f64, c.origin_y as f64);
            let x0 = tf * Point::new(c.bbox.x as f64 + shift, c.origin_y as f64);
            let x1 = tf * Point::new(c.bbox.x as f64 + shift + fw as f64, c.origin_y as f64);
            let bbox = R::new(x0.x.min(x1.x), o.y - a * size, x0.x.max(x1.x), o.y - d * size);
            let font = base_font(&c.font_name);
            let is_math = MATH_FONT_RE.is_match(&font);
            let st = styles.get(&font).copied().unwrap_or_default();
            let bold = st.bold || BOLD_RE.is_match(&font) || (!styles.contains_key(&font) && c.font_weight.is_bold());
            let italic = (c.is_italic || st.italic || ITALIC_RE.is_match(&font)) && !is_math;
            let mono = ((c.is_monospace || st.fixed) && !is_math) || MONO_RE.is_match(&font);
            let ch = c.char;
            if ('\u{FB00}'..='\u{FB06}').contains(&ch) {
                // 합자(ﬁ)는 글자 여러 개로 펼침
                use unicode_normalization::UnicodeNormalization;
                let s: Vec<char> = ch.to_string().nfkc().collect();
                let n = s.len() as f64;
                for (j, cc) in s.into_iter().enumerate() {
                    let w = bbox.w() / n;
                    let b = R::new(bbox.x0 + w * j as f64, bbox.y0, bbox.x0 + w * (j + 1) as f64, bbox.y1);
                    out.push(G { c: cc, bbox: b, ox: o.x + w * j as f64, oy: o.y, font: font.clone(), size, bold, italic, mono, nw: st.nowidth });
                }
                continue;
            }
            if ch == '\u{0}' { continue; }
            out.push(G { c: ch, bbox, ox: o.x, oy: o.y, font, size, bold, italic, mono, nw: st.nowidth });
        }
        out
    }

    /// 글자들을 내용 순서 그대로 (pdf_oxide extract_chars는 위치로 정렬해 버려서 직접 부름)
    fn content_chars(&self, i: usize) -> (Vec<pdf_oxide::layout::TextChar>, std::collections::HashSet<String>) {
        use pdf_oxide::extractors::TextExtractor;
        let mut filled = std::collections::HashSet::new();
        let mut run = || -> Option<Vec<pdf_oxide::layout::TextChar>> {
            let page = self.ox.get_page(i).ok()?;
            let dict = page.as_dict()?;
            let content = self.ox.get_page_content_data(i).ok()?;
            let mut ex = TextExtractor::new();
            ex.set_page_index(i as u32);
            if let Some(res) = dict.get("Resources") {
                ex.set_resources(res.clone());
                ex.set_document(&self.ox);
                let _ = self.ox.load_fonts_public(res, &mut ex);
                filled.extend(fill_std_widths(&mut ex));
            }
            let mut chars = ex.extract_owned(&content).ok()?;
            if let Some(res) = dict.get("Resources") {
                chars.extend(self.placed_form_chars(i, &content, res, &chars));
            }
            Some(chars)
        };
        match run() {
            Some(c) => (c, filled),
            None => (self.ox.extract_chars(i).unwrap_or_default(), std::collections::HashSet::new()),
        }
    }

    /// 쪽 전체를 그림 묶음(Form XObject)으로 감싼 PDF (IEEE Xplore 등에서 받은 파일)의 본문 글자.
    /// pdf_oxide는 `/PlacedPDF` 표시 안의 글자를 InDesign 그림으로 보고 버리는데, 본문이 대부분인지
    /// 보는 검사가 쪽 내용만 보고 그림 묶음 안은 보지 않아 본문이 통째로 빠짐. MuPDF(Python 쪽)는 다 읽음.
    /// → 그런 그림 묶음은 그 내용을 직접 넘겨 한 번 더 읽음 (같은 검사가 이번엔 묶음 안 글자를 봄).
    fn placed_form_chars(&self, i: usize, page_content: &[u8], page_res: &pdf_oxide::object::Object,
                         have: &[pdf_oxide::layout::TextChar]) -> Vec<pdf_oxide::layout::TextChar> {
        use pdf_oxide::content::{operators::Operator, parser::parse_content_stream};
        use pdf_oxide::extractors::TextExtractor;
        use pdf_oxide::object::Object;
        const TAG: &[u8] = b"PlacedPDF";
        let has_tag = |d: &[u8]| d.windows(TAG.len()).any(|w| w == TAG);
        // 쪽 내용에 표시가 있으면 pdf_oxide가 스스로 판단함
        if has_tag(page_content) { return Vec::new(); }
        let resolve = |o: &Object| -> Option<Object> {
            match o.as_reference() { Some(r) => self.ox.load_object(r).ok(), None => Some(o.clone()) }
        };
        let num = |o: &Object| o.as_real().or_else(|| o.as_integer().map(|v| v as f64));
        // PDF 행렬 곱 (m 다음 n): [a b c d e f]
        let mul = |m: [f64; 6], n: [f64; 6]| [
            m[0] * n[0] + m[1] * n[2], m[0] * n[1] + m[1] * n[3],
            m[2] * n[0] + m[3] * n[2], m[2] * n[1] + m[3] * n[3],
            m[4] * n[0] + m[5] * n[2] + n[4], m[4] * n[1] + m[5] * n[3] + n[5],
        ];
        let Some(xobjs) = page_res.as_dict().and_then(|r| r.get("XObject")).and_then(|x| resolve(x)) else { return Vec::new() };
        let Some(xobjs) = xobjs.as_dict() else { return Vec::new() };
        let Ok(ops) = parse_content_stream(page_content) else { return Vec::new() };

        let mut out = Vec::new();
        let mut stack: Vec<[f64; 6]> = Vec::new();
        let mut ctm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        for op in &ops {
            match op {
                Operator::SaveState => stack.push(ctm),
                Operator::RestoreState => ctm = stack.pop().unwrap_or(ctm),
                Operator::Cm { a, b, c, d, e, f } => {
                    ctm = mul([*a as f64, *b as f64, *c as f64, *d as f64, *e as f64, *f as f64], ctm);
                }
                Operator::Do { name } => {
                    let Some(r) = xobjs.get(name.as_str()).and_then(|o| o.as_reference()) else { continue };
                    let Ok(obj) = self.ox.load_object(r) else { continue };
                    let Some(fd) = obj.as_dict() else { continue };
                    if fd.get("Subtype").and_then(|s| s.as_name()) != Some("Form") { continue }
                    let Some(res) = fd.get("Resources").and_then(|x| resolve(x)) else { continue };
                    if !res.as_dict().is_some_and(|d| d.contains_key("Font")) { continue }   // 글자 없는 그림
                    let Ok(data) = obj.decode_stream_data() else { continue };
                    if !has_tag(&data) { continue }
                    let mtx = fd.get("Matrix").and_then(|m| m.as_array())
                        .filter(|a| a.len() == 6)
                        .and_then(|a| {
                            let v: Vec<f64> = a.iter().filter_map(num).collect();
                            (v.len() == 6).then(|| [v[0], v[1], v[2], v[3], v[4], v[5]])
                        })
                        .unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
                    let m = mul(mtx, ctm);
                    let mut ex = TextExtractor::new();
                    ex.set_page_index(i as u32);
                    ex.set_resources(res.clone());
                    ex.set_document(&self.ox);
                    let _ = self.ox.load_fonts_public(&res, &mut ex);
                    fill_std_widths(&mut ex);
                    let mut content = format!("{} {} {} {} {} {} cm\n", m[0], m[1], m[2], m[3], m[4], m[5]).into_bytes();
                    content.extend_from_slice(&data);
                    if let Ok(cs) = ex.extract_owned(&content) { out.extend(cs); }
                }
                _ => {}
            }
        }
        // 묶음 안에서 표시 밖에 있던 글자는 첫 번째 읽기에서 이미 나왔으므로 겹치는 것은 버림
        out.retain(|c| !have.iter().any(|h| h.char == c.char
            && (h.origin_x - c.origin_x).abs() < 0.5 && (h.origin_y - c.origin_y).abs() < 0.5));
        out
    }

    /// 디버그용: 글자 목록
    pub fn debug_glyphs(&self, i: usize) -> Vec<String> {
        let st = font_styles(self.page(i));
        let mut v: Vec<String> = st.iter().map(|(k, s)| format!("FONT {k} it{} b{} f{} nw{} dw{}", s.italic, s.bold, s.fixed, s.nowidth, s.dw)).collect();
        v.extend(self.glyphs(i).iter().map(|g| format!("{:?} {:.1} {:.1} {:.1} {:.1} {} {:.2}", g.c, g.bbox.x0, g.bbox.x1, g.ox, g.oy, g.font, g.size)));
        v
    }

    /// 쪽 하나의 덩어리들: [(rect, lines)] (PyMuPDF read_pages()의 한 쪽, absorb 전)
    pub fn raw_blocks(&self, i: usize) -> Vec<(R, Vec<Line>)> {
        let mid = self.info(i).rect.w() / 2.0;
        let lines = build_lines(self.glyphs(i), mid);
        build_blocks(lines, self.info(i).rect.w() / 2.0)
    }

    pub fn page_text_len_and(&self, i: usize, needles: &[&str]) -> (usize, Vec<bool>) {
        let t: String = self.glyphs(i).iter().map(|g| g.c).collect();
        let squash: String = t.chars().filter(|c| !c.is_whitespace()).collect();
        (t.chars().filter(|c| !c.is_whitespace()).count(),
         needles.iter().map(|n| squash.contains(&n.replace(' ', ""))).collect())
    }

    // ───── 그림 영역 ─────

    /// get_image_info() + cluster_drawings() 에 해당: (그림 상자들, 선·면 묶음 상자들)
    pub fn graphics(&self, i: usize) -> (Vec<R>, Vec<R>) {
        let page = self.page(i);
        let info = self.info(i);
        let cache = InterpreterCache::new();
        let mut ctx = Context::new(info.tf, KRect::new(0.0, 0.0, info.rect.x1, info.rect.y1), &cache,
                                   page.xref(), InterpreterSettings::default());
        let mut dev = GfxDevice::default();
        interpret_page(page, &mut ctx, &mut dev);
        (dev.images, cluster(dev.paths, 6.0))
    }

    // ───── 잘라 그리기 ─────

    /// 쪽의 r 영역을 dpi로 그림. transparent면 배경 투명.
    pub fn render_clip(&self, i: usize, r: &R, dpi: f64, transparent: bool) -> Pixmap {
        let page = self.page(i);
        let info = self.info(i);
        let s = dpi / 72.0;
        let (x0, y0) = ((r.x0 * s).floor(), (r.y0 * s).floor());
        let w = ((r.x1 * s).ceil() - x0).max(1.0).min(16000.0) as u16;
        let h = ((r.y1 * s).ceil() - y0).max(1.0).min(16000.0) as u16;
        let mut ctx = RenderContext::new(w, h);
        let tf = Affine::translate((-x0, -y0)) * Affine::scale(s) * info.tf;
        let cache = RenderCache::new();
        render_into(page, &cache, &InterpreterSettings::default(), &RenderSettings::default(), &mut ctx, tf);
        ctx.flush();
        let mut pm = Pixmap::new(w, h);
        let bg: AlphaColor<Srgb> = if transparent { AlphaColor::TRANSPARENT } else { AlphaColor::WHITE };
        ctx.render_with(&mut pm, &mut hayro::vello_cpu::Resources::default(),
                        hayro::vello_cpu::RasterizerSettings {
                            target_init: hayro::vello_cpu::TargetInit::Clear(bg), ..Default::default() });
        pm
    }
}

/// 폭 표(/Widths)가 없는 단순 글꼴(옛 스캔본 OCR 글자 층의 TimesNewRoman·Arial 등)에 표준 글꼴 폭을 채워 넣음.
/// pdf_oxide는 정식 표준 글꼴 이름(Times-Roman 등)일 때만 내장 폭을 쓰고 나머지는 모든 글자를 같은 폭으로 늘어놓아,
/// 낱말 안 글자 위치가 어긋나고 위치순 정렬에서 글자가 뒤섞임. MuPDF는 비슷한 글꼴로 바꿔 실제 폭을 씀.
/// 돌려주는 값: 폭을 채운 글꼴 이름(부분 글꼴 접두어 없이)
fn fill_std_widths(ex: &mut pdf_oxide::extractors::TextExtractor<'_>) -> Vec<String> {
    let mut done = Vec::new();
    for (key, f) in ex.get_font_set() {
        if f.widths.is_some() || !matches!(f.subtype.as_str(), "Type1" | "TrueType" | "MMType1") { continue }
        let name = base_font(&f.base_font);
        let bold = BOLD_RE.is_match(&name);
        let italic = ITALIC_RE.is_match(&name);
        let mut g = (*f).clone();
        let mut ws = vec![0.0f32; 256];
        for (code, w) in ws.iter_mut().enumerate() {
            let ch = g.get_encoded_char(code as u8).unwrap_or(code as u8 as char);
            *w = crate::stdwidths::width(&name, bold, italic, ch).unwrap_or(g.default_width);
        }
        g.widths = Some(ws);
        g.first_char = Some(0);
        g.last_char = Some(255);
        g.byte_to_width_table = std::sync::OnceLock::new();
        ex.add_font(key, g);
        done.push(name);
    }
    done
}

/// 글꼴 설명(FontDescriptor)의 Flags·ItalicAngle·FontWeight로 본 글꼴 성질 (MuPDF span flags에 해당)
#[derive(Clone, Copy, Default)]
struct FontStyle { italic: bool, bold: bool, fixed: bool, nowidth: bool, dw: f32 }

fn font_styles(page: &Page<'_>) -> std::collections::HashMap<String, FontStyle> {
    use hayro::hayro_syntax::object::{Array, Dict, Name, Number, Stream};
    let mut out = std::collections::HashMap::new();
    fn walk(fonts: &Dict<'_>, xo: &Dict<'_>, out: &mut std::collections::HashMap<String, FontStyle>, depth: u32) {
        for k in fonts.keys() {
            let Some(f) = fonts.get::<Dict<'_>>(k.as_ref()) else { continue };
            let Some(name) = f.get::<Name<'_>>(b"BaseFont") else { continue };
            let fd = f.get::<Dict<'_>>(b"FontDescriptor").or_else(|| {
                f.get::<Array<'_>>(b"DescendantFonts").and_then(|a| a.iter::<Dict<'_>>().next())
                    .and_then(|d| d.get::<Dict<'_>>(b"FontDescriptor"))
            });
            let sub = f.get::<Name<'_>>(b"Subtype").map(|n| n.as_str().to_string()).unwrap_or_default();
            // 폭 표(/Widths)가 없는 단순 글꼴: pdf_oxide는 기본 폭으로 글자를 늘어놓음 → 나중에 표준 글꼴 폭으로 바로잡음
            let nowidth = !f.contains_key(b"Widths") && sub != "Type0" && sub != "Type3";
            let Some(fd) = fd else {
                if nowidth { out.insert(base_font(name.as_str()), FontStyle { nowidth, dw: 550.0, ..Default::default() }); }
                continue
            };
            let flags = fd.get::<i64>(b"Flags").unwrap_or(0);
            let weight = fd.get::<Number>(b"FontWeight").map(|n| n.as_f64()).unwrap_or(0.0);
            // MuPDF는 글꼴 파일 자체(FreeType style flags)를 봄 → 글꼴 프로그램에서 읽고, 없으면 설명 값
            let prog = program_style(&fd);
            let angle = fd.get::<Number>(b"ItalicAngle").map(|n| n.as_f64()).unwrap_or(0.0);
            let st = match prog {
                Some(p) => FontStyle { italic: p.italic, bold: p.bold || flags & (1 << 18) != 0, fixed: p.fixed || flags & 1 != 0, ..Default::default() },
                None => FontStyle { italic: flags & 64 != 0 || angle.abs() > 0.5, bold: flags & (1 << 18) != 0 || weight >= 600.0, fixed: flags & 1 != 0, ..Default::default() },
            };
            let st = FontStyle { nowidth, dw: if flags & 1 != 0 { 600.0 } else { 500.0 }, ..st };
            out.insert(base_font(name.as_str()), st);
        }
        if depth < 3 {
            for k in xo.keys() {
                let Some(st) = xo.get::<Stream<'_>>(k.as_ref()) else { continue };
                let Some(r) = st.dict().get::<Dict<'_>>(b"Resources") else { continue };
                walk(&r.get::<Dict<'_>>(b"Font").unwrap_or_default(), &r.get::<Dict<'_>>(b"XObject").unwrap_or_default(), out, depth + 1);
            }
        }
    }
    let res = page.resources();
    walk(&res.fonts, &res.x_objects, &mut out, 0);
    out
}

/// 내장 글꼴 프로그램(Type1 / CFF / TrueType·OpenType)에 적힌 기울임·굵기·고정폭
fn program_style(fd: &hayro::hayro_syntax::object::Dict<'_>) -> Option<FontStyle> {
    use hayro::hayro_syntax::object::{Name, Stream};
    if let Some(st) = fd.get::<Stream<'_>>(b"FontFile") {
        let data = st.decoded().ok()?;
        let n = data.windows(5).position(|w| w == b"eexec").unwrap_or(data.len().min(8192));
        let head = String::from_utf8_lossy(&data[..n]);
        static ANG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/ItalicAngle\s+(-?[\d.]+)").unwrap());
        static WGT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/Weight\s*\(([^)]*)\)").unwrap());
        static FIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/isFixedPitch\s+true").unwrap());
        let ang: f64 = ANG.captures(&head).and_then(|c| c[1].parse().ok()).unwrap_or(0.0);
        let w = WGT.captures(&head).map(|c| c[1].to_string()).unwrap_or_default();
        return Some(FontStyle { italic: ang != 0.0, bold: w == "Bold" || w == "Black", fixed: FIX.is_match(&head), ..Default::default() });
    }
    if let Some(st) = fd.get::<Stream<'_>>(b"FontFile3") {
        let data = st.decoded().ok()?;
        let sub = st.dict().get::<Name<'_>>(b"Subtype").map(|n| n.as_str().to_string()).unwrap_or_default();
        if sub == "OpenType" { return sfnt_style(&data); }
        return cff_style(&data);
    }
    if let Some(st) = fd.get::<Stream<'_>>(b"FontFile2") {
        return sfnt_style(&st.decoded().ok()?);
    }
    None
}

fn sfnt_style(data: &[u8]) -> Option<FontStyle> {
    use skrifa::MetadataProvider;
    let f = skrifa::FontRef::new(data).ok()?;
    let a = f.attributes();
    Some(FontStyle {
        italic: a.style != skrifa::attribute::Style::Normal,
        bold: a.weight.value() >= 700.0,
        fixed: f.metrics(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default()).is_monospace,
        ..Default::default()
    })
}

/// CFF Top DICT의 ItalicAngle(12 2)·Weight(4)·isFixedPitch(12 1)
fn cff_style(d: &[u8]) -> Option<FontStyle> {
    let u16at = |p: usize| -> Option<usize> { Some(((*d.get(p)? as usize) << 8) | *d.get(p + 1)? as usize) };
    let offat = |p: usize, sz: usize| -> Option<usize> { let mut v = 0; for k in 0..sz { v = (v << 8) | *d.get(p + k)? as usize } Some(v) };
    // INDEX → (항목들의 [시작, 끝) 목록, 다음 위치)
    let index = |p: usize| -> Option<(Vec<(usize, usize)>, usize)> {
        let count = u16at(p)?;
        if count == 0 { return Some((vec![], p + 2)); }
        let osz = *d.get(p + 2)? as usize;
        let base = p + 3 + (count + 1) * osz - 1;
        let mut v = vec![];
        for i in 0..count { v.push((base + offat(p + 3 + i * osz, osz)?, base + offat(p + 3 + (i + 1) * osz, osz)?)) }
        let end = base + offat(p + 3 + count * osz, osz)?;
        Some((v, end))
    };
    let hdr = *d.get(2)? as usize;
    let (_, p) = index(hdr)?;
    let (tops, p) = index(p)?;
    let (strs, _) = index(p)?;
    let &(a, b) = tops.first()?;
    let dict = d.get(a..b)?;
    let (mut ops, mut i) = (Vec::<f64>::new(), 0usize);
    let (mut angle, mut weight, mut fixed) = (0.0, None::<usize>, false);
    while i < dict.len() {
        let b0 = dict[i];
        match b0 {
            32..=246 => { ops.push(b0 as f64 - 139.0); i += 1 }
            247..=250 => { ops.push(((b0 as f64 - 247.0) * 256.0) + *dict.get(i + 1)? as f64 + 108.0); i += 2 }
            251..=254 => { ops.push(-((b0 as f64 - 251.0) * 256.0) - *dict.get(i + 1)? as f64 - 108.0); i += 2 }
            28 => { ops.push(i16::from_be_bytes([*dict.get(i + 1)?, *dict.get(i + 2)?]) as f64); i += 3 }
            29 => { ops.push(i32::from_be_bytes([*dict.get(i + 1)?, *dict.get(i + 2)?, *dict.get(i + 3)?, *dict.get(i + 4)?]) as f64); i += 5 }
            30 => {
                // 실수: 4비트씩, 0xf에서 끝
                let mut s = String::new();
                i += 1;
                'r: while i < dict.len() {
                    for nib in [dict[i] >> 4, dict[i] & 15] {
                        match nib { 0..=9 => s.push((b'0' + nib) as char), 0xa => s.push('.'), 0xb => s.push('E'), 0xc => s.push_str("E-"), 0xe => s.push('-'), 0xf => { i += 1; break 'r } _ => {} }
                    }
                    i += 1;
                }
                ops.push(s.parse().unwrap_or(0.0));
            }
            12 => {
                let op2 = *dict.get(i + 1)?;
                if op2 == 2 { angle = ops.last().copied().unwrap_or(0.0) }
                if op2 == 1 { fixed = ops.last().copied().unwrap_or(0.0) != 0.0 }
                ops.clear(); i += 2;
            }
            _ => {
                if b0 == 4 { weight = ops.last().map(|&v| v as usize) }
                ops.clear(); i += 1;
            }
        }
    }
    let wname = weight.and_then(|sid| match sid {
        383 => Some("Black".to_string()), 384 => Some("Bold".to_string()),
        s if s >= 391 => strs.get(s - 391).and_then(|&(a, b)| d.get(a..b)).map(|x| String::from_utf8_lossy(x).into_owned()),
        _ => None,
    }).unwrap_or_default();
    Some(FontStyle { italic: angle != 0.0, bold: wname == "Bold" || wname == "Black", fixed, ..Default::default() })
}

#[derive(Default)]
struct GfxDevice { images: Vec<R>, paths: Vec<R> }

fn krect(r: KRect) -> R { R::new(r.x0, r.y0, r.x1, r.y1) }

impl<'a> Device<'a> for GfxDevice {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, _: &DrawMode) {
        self.paths.push(krect(props.transform.transform_rect_bbox(path.bounding_box())));
    }
    fn draw_rect(&mut self, rect: &KRect, props: DrawProps<'a>, _: &DrawMode) {
        self.paths.push(krect(props.transform.transform_rect_bbox(*rect)));
    }
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_glyph_run(&mut self, _: &GlyphRun<'_, 'a>, _: DrawProps<'a>, _: &DrawMode) {}
    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let local = KRect::new(0.0, 0.0, image.width() as f64, image.height() as f64);
        self.images.push(krect(props.transform.transform_rect_bbox(local)));
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// cluster_drawings(x_tolerance, y_tolerance): 가까운 선·면 상자끼리 묶음
fn cluster(rects: Vec<R>, tol: f64) -> Vec<R> {
    let mut rs: Vec<R> = rects.into_iter().filter(|r| r.w() >= 0.0 && r.h() >= 0.0 && r.x1.is_finite()).collect();
    loop {
        let mut merged = false;
        let mut out: Vec<R> = Vec::with_capacity(rs.len());
        for r in rs {
            let mut cur = r;
            let mut k = 0;
            while k < out.len() {
                let o = out[k];
                let near = cur.x0 - tol <= o.x1 && o.x0 <= cur.x1 + tol && cur.y0 - tol <= o.y1 && o.y0 <= cur.y1 + tol;
                if near { cur = cur.or(&o); out.swap_remove(k); merged = true; } else { k += 1; }
            }
            out.push(cur);
        }
        rs = out;
        if !merged { break; }
    }
    rs
}

// ───────────────────────── 줄·덩어리 만들기 ─────────────────────────

fn span_from(g: &G) -> Span {
    let is_math = MATH_FONT_RE.is_match(&g.font);
    Span {
        text: String::new(), chars: vec![], bbox: g.bbox, font: g.font.clone(), size: g.size,
        origin: (g.ox, g.oy), bold: g.bold, italic: g.italic, mono: g.mono,
        mathit: MATH_ITALIC_RE.is_match(&g.font), ismath: is_math,
    }
}

fn same_style(s: &Span, g: &G) -> bool {
    s.font == g.font && (s.size - g.size).abs() < 0.01 && s.bold == g.bold && s.italic == g.italic
        && s.mono == g.mono && (s.origin.1 - g.oy).abs() < 0.5
}

/// 글자들을 줄로: 같은 기준선끼리 → x로 정렬 → 넓은 틈에서 자름 → 작은 위·아래첨자 조각은 옆 줄에 붙임
fn build_lines(mut gs: Vec<G>, mid: f64) -> Vec<Line> {
    if gs.is_empty() { return vec![]; }
    gs.sort_by(|a, b| a.oy.total_cmp(&b.oy).then(a.ox.total_cmp(&b.ox)));
    // 1) 기준선 묶음
    let mut rows: Vec<Vec<G>> = vec![];
    for g in gs {
        if let Some(row) = rows.last_mut() {
            let r0 = &row[0];
            if (g.oy - r0.oy).abs() <= (0.12 * r0.size.min(g.size)).max(0.4) { row.push(g); continue; }
        }
        rows.push(vec![g]);
    }
    // 2) 넓은 틈에서 자르기
    let mut segs: Vec<Vec<G>> = vec![];
    for mut row in rows {
        row.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
        // 이 줄의 보통 낱말 간격. 옛 스캔본 OCR 글자 층은 글자 크기를 작게 적고 낱말 사이를 크게 벌려 두어
        // (글자 크기의 1.5~2.5배) 고정 기준으로 자르면 낱말마다 조각남 → OCR 글꼴 줄은 낱말 간격의 2배보다 넓을 때만 자름
        let mut gaps: Vec<f64> = vec![];
        let mut pe: Option<f64> = None;
        for g in row.iter().filter(|g| !g.c.is_whitespace()) {
            if let Some(e) = pe { let d = g.bbox.x0 - e; if d > 0.15 * g.size { gaps.push(d / g.size); } }
            pe = Some(pe.map_or(g.bbox.x1, |e| e.max(g.bbox.x1)));
        }
        gaps.sort_by(|a, b| a.total_cmp(b));
        let word_gap = if gaps.len() >= 4 { gaps[gaps.len() / 2] } else { 0.0 };
        // 보통 PDF(표의 칸 사이도 넓음)에는 적용하지 않음
        let ocr = row.iter().filter(|g| g.nw).count() * 2 > row.len();
        let split_at = if ocr { (2.0 * word_gap).clamp(1.0, 4.0) } else { 1.0 };
        let mut cur: Vec<G> = vec![];
        let mut end = f64::MIN;
        for g in row {
            // pdf_oxide가 끼워 넣은 공백이 단 사이 여백을 덮는 경우가 있어, 넓은 공백은 버리고 공백은 틈 계산에서 뺌
            if g.c.is_whitespace() {
                if g.bbox.w() > 0.8 * g.size || cur.is_empty() { continue; }
                cur.push(g);
                continue;
            }
            if !cur.is_empty() {
                let gap = g.bbox.x0 - end;
                let sz = g.size.max(cur.last().unwrap().size);
                // 쪽 가운데(단 사이 여백)를 건너는 틈은 늘 자름
                let crosses_mid = gap > 1.0 * sz && end <= mid + 2.0 && g.bbox.x0 >= mid - 2.0;
                if gap > split_at * sz || crosses_mid || g.bbox.x1 < end - 2.0 * sz {
                    segs.push(std::mem::take(&mut cur));
                    end = f64::MIN;
                }
            }
            end = end.max(g.bbox.x1);
            cur.push(g);
        }
        if !cur.is_empty() { segs.push(cur); }
    }
    // 앞뒤 공백만 있는 조각 버림
    segs.retain(|s| s.iter().any(|g| !g.c.is_whitespace()));
    // 3) 작은 글씨 조각(첨자)을 가까운 큰 글씨 줄에 붙임
    let bb = |s: &Vec<G>| { let mut r = s[0].bbox; for g in &s[1..] { r = r.or(&g.bbox); } r };
    let main_size = |s: &Vec<G>| s.iter().filter(|g| !g.c.is_whitespace()).map(|g| g.size).fold(0.0, f64::max);
    let base = |s: &Vec<G>| { let m = main_size(s); s.iter().find(|g| (g.size - m).abs() < 0.01).map(|g| g.oy).unwrap_or(s[0].oy) };
    let mut order: Vec<usize> = (0..segs.len()).collect();
    order.sort_by(|&a, &b| main_size(&segs[a]).total_cmp(&main_size(&segs[b])));
    let mut alive = vec![true; segs.len()];
    for &i in &order {
        let (si, ri, bi) = (main_size(&segs[i]), bb(&segs[i]), base(&segs[i]));
        let mut best: Option<(usize, f64)> = None;
        for j in 0..segs.len() {
            if j == i || !alive[j] { continue; }
            let sj = main_size(&segs[j]);
            if si >= sj * 0.9 { continue; }
            let (rj, bj) = (bb(&segs[j]), base(&segs[j]));
            let dy = bi - bj;
            if dy.abs() > 0.6 * sj || dy.abs() < 0.05 * sj { continue; }
            let gap = (ri.x0 - rj.x1).max(rj.x0 - ri.x1);
            if gap > 0.5 * sj { continue; }
            let score = gap.max(0.0) + dy.abs() * 0.1;
            if best.map(|b| score < b.1).unwrap_or(true) { best = Some((j, score)); }
        }
        if let Some((j, _)) = best {
            let moved = std::mem::take(&mut segs[i]);
            segs[j].extend(moved);
            segs[j].sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
            alive[i] = false;
        }
    }
    // 4) span 만들기 (공백 글자는 앞 span에 붙임; 틈이 벌어졌는데 공백이 없으면 공백을 넣음)
    let mut lines = vec![];
    for (k, seg) in segs.into_iter().enumerate() {
        if !alive[k] || seg.is_empty() { continue; }
        let mut spans: Vec<Span> = vec![];
        let mut prev_x1: Option<f64> = None;
        for g in seg {
            if let (Some(px), Some(last)) = (prev_x1, spans.last_mut()) {
                let lastc = last.chars.last().map(|c| c.c).unwrap_or(' ');
                if !g.c.is_whitespace() && !lastc.is_whitespace() && g.bbox.x0 - px > 0.2 * g.size.max(last.size) {
                    last.chars.push(Ch { c: ' ', bbox: R::new(px, last.bbox.y0, px, last.bbox.y1) });
                }
            }
            if g.c.is_whitespace() {
                if let Some(last) = spans.last_mut() {
                    if last.chars.last().map(|c| c.c != ' ').unwrap_or(true) {
                        last.chars.push(Ch { c: ' ', bbox: R::new(g.bbox.x0, last.bbox.y0, g.bbox.x1.max(g.bbox.x0), last.bbox.y1) });
                    }
                }
                continue;
            }
            prev_x1 = Some(prev_x1.map(|p| p.max(g.bbox.x1)).unwrap_or(g.bbox.x1));
            match spans.last_mut() {
                Some(s) if same_style(s, &g) => s.chars.push(Ch { c: g.c, bbox: g.bbox }),
                _ => {
                    let mut s = span_from(&g);
                    s.chars.push(Ch { c: g.c, bbox: g.bbox });
                    spans.push(s);
                }
            }
        }
        for s in spans.iter_mut() {
            while s.chars.last().map(|c| c.c == ' ').unwrap_or(false) && s.chars.len() > 1 { s.chars.pop(); }
            s.recompute();
        }
        // 마지막 span 끝의 공백은 지움 (PyMuPDF도 줄 끝 공백 없음)
        if spans.is_empty() { continue; }
        let mut r = spans[0].bbox;
        for s in &spans[1..] { r = r.or(&s.bbox); }
        lines.push(Line { bbox: r, spans, grp: None });
    }
    lines
}

/// 줄들을 덩어리로: 위에서 아래로, 바로 위 줄과 가깝고 가로로 겹치면 같은 덩어리
fn build_blocks(mut lines: Vec<Line>, mid: f64) -> Vec<(R, Vec<Line>)> {
    lines.sort_by(|a, b| a.bbox.y0.total_cmp(&b.bbox.y0).then(a.bbox.x0.total_cmp(&b.bbox.x0)));
    // 2단 쪽인지: 왼쪽 절반에만 있는 줄과 오른쪽 절반에만 있는 줄이 둘 다 많으면
    let left = lines.iter().filter(|l| l.bbox.x1 < mid + 5.0 && l.bbox.w() > 0.3 * mid).count();
    let right = lines.iter().filter(|l| l.bbox.x0 > mid - 5.0 && l.bbox.w() > 0.3 * mid).count();
    let two_col = left >= 5 && right >= 5;
    let mut blocks: Vec<(R, Vec<Line>)> = vec![];
    let size_of = |l: &Line| l.spans.iter().map(|s| s.size).fold(0.0, f64::max);
    let base_of = |l: &Line| { let m = size_of(l); l.spans.iter().find(|s| (s.size - m).abs() < 0.01).map(|s| s.origin.1).unwrap_or(l.bbox.y1) };
    static CAP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\s*(Figure|Fig\.|Table|Algorithm|Listing)\s*([A-Z]?\d+)\s*[:.|]").unwrap());
    for ln in lines {
        let sz = size_of(&ln);
        let b = base_of(&ln);
        let mut best: Option<(usize, f64)> = None;
        // 캡션 줄은 늘 새 덩어리 (그림 안 글자·표 내용과 붙지 않게)
        if CAP.is_match(&ln.text()) { blocks.push((ln.bbox, vec![ln])); continue; }
        for (k, (r, ls)) in blocks.iter().enumerate() {
            let last = ls.last().unwrap();
            let lsz = size_of(last);
            let pitch = b - base_of(last);
            let ov = overlap_x(&ln.bbox, r);
            let minw = ln.bbox.w().min(r.w()).max(1.0);
            let same_base = pitch.abs() < 0.3 * sz;
            let ok = if same_base {
                // 같은 높이 조각("1  Introduction", 양쪽 정렬로 벌어진 낱말): 가까우면 합침. 단 사이 여백(쪽 가운데)을 건너면 안 됨
                let (gx0, gx1) = if ln.bbox.x0 >= last.bbox.x1 { (last.bbox.x1, ln.bbox.x0) } else { (ln.bbox.x1, last.bbox.x0) };
                let gap = gx1 - gx0;
                let crosses_mid = two_col && gx0 <= mid + 2.0 && gx1 >= mid - 2.0;
                gap < 1.6 * sz.max(lsz) && !crosses_mid && (ls.len() == 1 || (ln.bbox.x0 >= r.x0 - 1.0 && ln.bbox.x1 <= r.x1 + 1.0))
            } else {
                pitch > 0.0 && pitch <= 1.5 * sz.max(lsz) && ov > 0.3 * minw
                    && ln.bbox.y0 - last.bbox.y1 < 0.45 * sz.max(lsz)
                    && (sz - lsz).abs() <= 0.25 * sz.max(lsz)
                    // 새 문단: 앞 줄이 일찍 끝나고 이 줄이 들여 써짐
                    && !(ln.bbox.x0 > last.bbox.x0 + 0.6 * sz && ln.bbox.x0 < last.bbox.x0 + 4.0 * sz
                         && last.bbox.x1 < r.x1 - 1.5 * sz)
            };
            if ok {
                let score = pitch.abs();
                if best.map(|x| score < x.1).unwrap_or(true) { best = Some((k, score)); }
            }
        }
        match best {
            Some((k, _)) => { blocks[k].0 = blocks[k].0.or(&ln.bbox); blocks[k].1.push(ln); }
            None => blocks.push((ln.bbox, vec![ln])),
        }
    }
    blocks
}

/// RGBA 픽셀(사전곱) 영역을 PNG로
pub fn png_of(pm: &Pixmap) -> Vec<u8> { pm.clone().into_png().unwrap_or_default() }
