"""정적 PDF 해석기 (딥러닝 모델 없음, 시제품).

PDF에 들어 있는 텍스트 레이어를 PyMuPDF로 읽고, 글꼴·크기·좌표 규칙만으로 구조를 복원한다.
- 글자는 PDF에 있는 그대로라 틀릴 일이 없다 (OCR·환각 없음)
- 2단 읽기 순서: 페이지를 "전체 폭 요소"로 띠를 나누고, 띠마다 왼쪽 단 → 오른쪽 단
- 제목/절: 굵기·크기 + 번호 패턴. 위첨자·아래첨자는 글자 크기와 기준선으로 판단
- 그림·표·알고리즘: 캡션(Figure N / Table N)을 기준으로 주변 영역을 잘라 PNG로
- 수식(display): 수식 글꼴 비율로 찾아 원본 그대로 잘라 넣음 (LaTeX 복원은 하지 않음)
- 코드: 고정폭 글꼴 줄 묶음을 원본 그대로 잘라 그림으로 넣음
- 참고문헌: 내어쓰기(hanging indent)·[n] 번호로 항목을 하나씩 나눔

출력은 paper2epub.clean_markdown()이 받는 Markdown이다.
"""
from __future__ import annotations

import re
import unicodedata
from collections import Counter
from pathlib import Path

import pymupdf

MATH_FONT_RE = re.compile(
    r"CMMI|CMSY|CMEX|CMBSY|MSBM|MSAM|EUFM|EUSM|EUEX|RSFS|Math|txmi|txsy|txex|txsys|rtxmi|rtxsy|"
    r"NewTX|ntxmi|ntxsy|ntxex|ntxsym|MTMI|MTSY|MTEX|stmary|wasy|esint|bbm|dsrom|Symbol|STIX|"
    r"lcmss|zxxrl|mathx|LMMath|BBold", re.I)
MATH_ITALIC_RE = re.compile(r"CMMI|txmi|rtxmi|ntxmi|NewTXMI|MTMI|MathItalic|LMMathItalic", re.I)
BOLD_RE = re.compile(r"Bold|CMBX|Semibold|SemiBold|Medi|Black|Heavy|\bBX|-B\b|Demi", re.I)
ITALIC_RE = re.compile(r"Italic|Oblique|CMTI|CMSL|-It\b|Ital|-Slant", re.I)
MONO_RE = re.compile(r"Mono|CMTT|CMITT|Courier|Inconsolata|Consol|Menlo|xb?tt|SFTT|lmtt|beramono|FiraCode|SourceCode", re.I)

CAPTION_START = re.compile(r"^(Figure|Fig\.|Table|Algorithm|Listing)\s*([A-Z]?\d+)\s*[:.|]", re.I)
KNOWN_HEADINGS = {
    "abstract", "references", "bibliography", "acknowledgements", "acknowledgments",
    "acknowledgement", "acknowledgment", "appendix", "appendices", "introduction",
    "related work", "conclusion", "conclusions", "ethics statement", "reproducibility statement",
    "impact statement", "broader impact", "broader impacts", "limitations", "supplementary material",
    "contents", "author contributions",
}
ROMAN_HEADING = re.compile(r"^([IVX]{1,5})\.\s+([A-Z].{0,110})$")
NUMBERED_HEADING = re.compile(r"^((?:\d{1,2}|[A-H])(?:\.\d{1,2}){0,3})\.?\s+([A-Z].{0,110})$")
BULLET_RE = re.compile(r"^[•◦▪∙‣●○■□–]\s*")


def _words() -> set[str]:
    p = Path("/usr/share/dict/words")
    try:
        return {w.strip().lower() for w in p.read_text(errors="ignore").splitlines()}
    except OSError:
        return set()


WORDS = _words()


def _is_word(w: str) -> bool:
    w = w.lower()
    if w in WORDS:
        return True
    for suf in ("s", "es", "ed", "d", "ing", "ly", "al", "ally", "er", "ers", "ions", "ity", "ies"):
        if w.endswith(suf) and len(w) > len(suf) + 2:
            stem = w[: -len(suf)]
            if stem in WORDS or stem + "e" in WORDS or (suf == "ies" and stem + "y" in WORDS):
                return True
    return False


def dehyphen(a: str, b: str) -> str:
    """줄 끝 하이픈 처리: infor- + mation → information, state-of-the- + art → 유지."""
    m = re.search(r"([A-Za-z]+)-$", a)
    n = re.match(r"([a-z]+)", b)
    if not m or not n:
        return a + b if a.endswith("-") else a + " " + b
    left, right = m.group(1), n.group(1)
    if re.search(r"\S-[A-Za-z]+-$", a) or left.isupper() or re.search(r"\d", left):
        return a + b                                   # state-of-the-art, NIAH-style
    if _is_word(left + right):
        return a[:-1] + b
    if _is_word(left) and _is_word(right):
        return a + b                                   # 원래 복합어 (task-specific)
    return a[:-1] + b


def esc(t: str) -> str:
    t = t.replace("\\", "\\\\")
    return re.sub(r"([*_`\[\]$<>])", r"\\\1", t)


# ───────────────────────── 글자 덩어리 ─────────────────────────

class Block:
    __slots__ = ("rect", "lines", "kind", "size", "math", "bold", "text", "page", "col", "extra", "font")

    def __init__(self, rect, lines, page):
        self.rect, self.lines, self.page = pymupdf.Rect(rect), lines, page
        self.kind, self.col, self.extra = "other", "full", {}
        chars, fonts = Counter(), Counter()
        mathc = boldc = total = 0
        for ln in lines:
            for s in ln["spans"]:
                n = len(s["text"].strip())
                total += n
                chars[round(s["size"], 1)] += n
                fonts[_family(s["font"])] += n
                if MATH_FONT_RE.search(s["font"]):
                    mathc += n
                if s["bold"]:
                    boldc += n
        self.size = chars.most_common(1)[0][0] if chars else 0
        self.font = fonts.most_common(1)[0][0] if fonts else ""
        self.math = mathc / total if total else 0
        self.bold = boldc / total if total else 0
        self.text = " ".join("".join(s["text"] for s in ln["spans"]).strip() for ln in lines).strip()


def _family(font: str) -> str:
    """글꼴 이름에서 크기 숫자를 뺀 계열 이름: LMRoman10-Regular → LMRoman-Regular"""
    return re.sub(r"\d+", "", font.split("+")[-1])


def _span_attrs(s):
    f = s["font"]
    s["bold"] = bool(s["flags"] & 16) or bool(BOLD_RE.search(f))
    s["italic"] = (bool(s["flags"] & 2) or bool(ITALIC_RE.search(f))) and not MATH_FONT_RE.search(f)
    s["mono"] = bool(s["flags"] & 8 and not MATH_FONT_RE.search(f)) or bool(MONO_RE.search(f))
    s["mathit"] = bool(MATH_ITALIC_RE.search(f))
    s["text"] = unicodedata.normalize("NFKC", s["text"]) if any(0xFB00 <= ord(c) <= 0xFB06 for c in s["text"]) \
        else s["text"]
    return s


def merge_same_baseline(lines):
    """양쪽 정렬로 낱말 사이가 넓으면 PyMuPDF가 한 줄을 여러 줄로 쪼갬 → 같은 높이끼리 다시 합침"""
    out = []
    for ln in lines:
        r = ln["bbox"]
        for o in out:
            q = o["bbox"]
            ov = min(q.y1, r.y1) - max(q.y0, r.y0)
            if ov > 0.6 * min(q.height, r.height) and (r.x0 >= q.x1 - 1 or r.x1 <= q.x0 + 1):
                o["spans"] = sorted(o["spans"] + ln["spans"], key=lambda s: s["bbox"][0])
                o["bbox"] = q | r
                break
        else:
            out.append({"bbox": pymupdf.Rect(r), "spans": list(ln["spans"])})
    out.sort(key=lambda l: (round(l["bbox"].y0), l["bbox"].x0))
    for ln in out:                       # 합친 조각 사이에 공백 넣기
        sp = ln["spans"]
        for a, b in zip(sp, sp[1:]):
            if b["bbox"][0] - a["bbox"][2] > 0.15 * a["size"] and not a["text"].endswith(" ") \
                    and not b["text"].startswith(" "):
                a["text"] += " "
                x1 = a["bbox"][2]
                a.setdefault("chars", []).append({"c": " ", "bbox": (x1, a["bbox"][1], x1, a["bbox"][3])})
    return out


def read_pages(doc):
    pages = []
    flags = pymupdf.TEXTFLAGS_DICT & ~pymupdf.TEXT_PRESERVE_LIGATURES & ~pymupdf.TEXT_PRESERVE_IMAGES
    for page in doc:
        d = page.get_text("rawdict", flags=flags)
        blocks = []
        for b in d["blocks"]:
            lines = []
            for ln in b.get("lines", []):
                if abs(ln["dir"][0] - 1) > 0.01:          # 세로로 쓴 글자 (arXiv 스탬프 등)
                    continue
                for s in ln["spans"]:
                    s["text"] = "".join(c["c"] for c in s.get("chars", []))
                spans = [_span_attrs(s) for s in ln["spans"] if s["text"]]
                if spans and "".join(s["text"] for s in spans).strip():
                    lines.append({"bbox": pymupdf.Rect(ln["bbox"]), "spans": spans})
            lines = merge_same_baseline(lines)
            if lines:
                r = pymupdf.Rect(lines[0]["bbox"])
                for ln in lines[1:]:
                    r |= ln["bbox"]
                blocks.append((r, lines))
        pages.append(absorb_inline_fragments(blocks))
    return pages


def absorb_inline_fragments(blocks):
    """∫ 같은 큰 기호가 글자 하나짜리 덩어리로 떨어져 나온 경우, 같은 높이의 옆 줄에 다시 붙임"""
    keep = []
    small = [(r, ls) for r, ls in blocks if len(ls) == 1 and len("".join(s["text"] for s in ls[0]["spans"]).strip()) <= 3]
    others = [(r, ls) for r, ls in blocks if (r, ls) not in small]
    for r, ls in small:
        frag = ls[0]
        size = max(s["size"] for s in frag["spans"])
        target = None
        for r2, ls2 in others:
            for ln in ls2:
                q = ln["bbox"]
                ov = min(q.y1, frag["bbox"].y1) - max(q.y0, frag["bbox"].y0)
                gap = max(q.x0 - frag["bbox"].x1, frag["bbox"].x0 - q.x1, 0)
                if ov > 0.5 * min(q.height, frag["bbox"].height) and gap < 3 * size:
                    target = ln; break
            if target:
                break
        if target is None:
            keep.append((r, ls)); continue
        target["spans"] = sorted(target["spans"] + frag["spans"], key=lambda s: s["bbox"][0])
        target["bbox"] |= frag["bbox"]
    out = []
    for r, ls in others + keep:
        rr = pymupdf.Rect(ls[0]["bbox"])
        for ln in ls[1:]:
            rr |= ln["bbox"]
        out.append((rr, ls))
    return out


# ───────────────────────── 분류 ─────────────────────────

def _norm(t):
    return re.sub(r"\d+", "#", t.lower()).strip()


def drop_running(pages, heights):
    """페이지마다 반복되는 머리말·꼬리말, 쪽 번호 제거"""
    cnt = Counter()
    for pno, blocks in enumerate(pages):
        H = heights[pno]
        for r, lines in blocks:
            if r.y1 < 0.09 * H or r.y0 > 0.91 * H:
                cnt[_norm(" ".join("".join(s["text"] for s in l["spans"]) for l in lines))] += 1
    rep = {k for k, v in cnt.items() if v >= max(2, len(pages) * 0.3)}
    out = []
    for pno, blocks in enumerate(pages):
        H = heights[pno]
        keep = []
        for r, lines in blocks:
            t = " ".join("".join(s["text"] for s in l["spans"]) for l in lines).strip()
            if r.y1 < 0.09 * H or r.y0 > 0.91 * H:
                if _norm(t) in rep or re.fullmatch(r"[\divxlcIVXLC]{1,5}|Page \d+.*", t):
                    continue
            keep.append((r, lines))
        out.append(keep)
    return out


def _max_gap(ln):
    g, prev = 0, None
    for s in ln["spans"]:
        if prev is not None:
            g = max(g, s["bbox"][0] - prev)
        prev = s["bbox"][2]
    return g


def classify(b: Block, body: float, colw: float, body_font: str = ""):
    t = b.text
    nlines = len(b.lines)
    widths = [ln["bbox"].width for ln in b.lines]
    tabular = sum(1 for ln in b.lines if _max_gap(ln) > 1.6 * body) >= max(1, nlines * 0.5)
    if CAPTION_START.match(t):
        return "caption"
    low = re.sub(r"^[\dA-H.]+\s+", "", t).lower().strip(" .:")
    if nlines <= 2 and len(t) < 130 and b.size >= body * 0.7 and b.math < 0.3 and not t.endswith("."):
        letters = [c for c in t if c.isalpha()]
        allcaps = len(letters) >= 4 and sum(c.isupper() for c in letters) >= 0.9 * len(letters)
        spans = [s for ln in b.lines for s in ln["spans"] if s["text"].strip()]
        italic = bool(spans) and all(s["italic"] for s in spans)
        if ROMAN_HEADING.match(t) and (allcaps or b.bold > 0.6):
            return "heading"                      # IEEE: "III. SYSTEM DESIGN" (작은 대문자)
        if re.match(r"^[A-H]\.\s+[A-Z]", t) and (italic or b.bold > 0.6) and nlines == 1:
            return "heading"                      # IEEE: "A. Threat Model" (기울임)
        if t.lower().strip(" .:") in KNOWN_HEADINGS and allcaps and nlines == 1:
            return "heading"                      # 작은 대문자 "REFERENCES"
        if NUMBERED_HEADING.match(t) and (b.bold > 0.6 or allcaps) and b.size >= body * 0.8:
            return "heading"                      # 본문보다 작은 굵은 절 제목 (ACM 저널 등)
    if nlines <= 3 and len(t) < 130 and b.size >= body * 0.95 and b.math < 0.3:
        distinct = bool(body_font) and b.font != body_font and not ITALIC_RE.search(b.font) \
            and not MONO_RE.search(b.font) and not MATH_FONT_RE.search(b.font)
        strong = b.bold > 0.6 or b.size > body * 1.12 or distinct
        if strong and (NUMBERED_HEADING.match(t) or t.lower().strip(" .:") in KNOWN_HEADINGS
                       or low in KNOWN_HEADINGS):
            return "heading"
        if strong and b.size > body * 1.12 and nlines <= 2 and not t.endswith("."):
            return "heading"
        if t.lower().strip(" .:") in KNOWN_HEADINGS and nlines == 1:   # 작은 대문자 ABSTRACT 등
            return "heading"
    if all(_is_mono_line(ln) for ln in b.lines):
        return "other"                       # 코드 (연산자만 수식 글꼴)
    words = sum(1 for ln in b.lines for s in ln["spans"] if not MATH_FONT_RE.search(s["font"])
                for w in re.findall(r"[A-Za-z]{3,}", s["text"]))
    if b.math >= 0.25 and not tabular and words < 6:
        avg = sum(len("".join(s["text"] for s in ln["spans"])) for ln in b.lines) / nlines
        if avg < 110:
            return "math"
    if re.search(r"\(\d{1,3}[a-z]?\)\s*$", t) and b.math > 0.05 and words < 6 and max(widths) < colw * 1.02 and nlines <= 4:
        return "math"
    if not tabular and abs(b.size - body) <= body * 0.13 and b.math < 0.35:
        if (nlines >= 2 and sum(widths) / nlines >= colw * 0.55) or (nlines == 1 and len(t) >= 50):
            return "prose"
    return "other"


# ───────────────────────── 그림·표 영역 ─────────────────────────

def graphics_rects(page):
    rects = [pymupdf.Rect(i["bbox"]) for i in page.get_image_info()]
    try:
        rects += [pymupdf.Rect(r) for r in page.cluster_drawings(x_tolerance=6, y_tolerance=6)]
    except Exception:
        pass
    pr = page.rect
    return [r & pr for r in rects if r.width > 4 and r.height > 4 and (r & pr).get_area() > 60]


def _overlap_x(a, b):
    return max(0, min(a.x1, b.x1) - max(a.x0, b.x0))


def find_float_regions(blocks, gfx, page_rect, colbox):
    """캡션마다 그림·표 영역을 정함. 반환: [(caption_block, region_rect, kind)]"""
    used = set()
    regions = []
    mid = page_rect.width / 2

    def inside_gfx(b):
        return any((b.rect & g).get_area() > 0.7 * max(b.rect.get_area(), 1) for g in gfx)

    for cap in blocks:
        if cap.kind != "caption":
            continue
        word = CAPTION_START.match(cap.text).group(1).lower()
        if cap.rect.x0 < mid - 20 and cap.rect.x1 > mid + 20:
            span = pymupdf.Rect(colbox.x0, 0, colbox.x1, 0)
        elif cap.rect.x1 <= mid + 20:
            span = pymupdf.Rect(colbox.x0, 0, mid, 0)
        else:
            span = pymupdf.Rect(mid, 0, colbox.x1, 0)
        span.x0, span.x1 = min(span.x0, cap.rect.x0), max(span.x1, cap.rect.x1)

        def gather(direction):
            items = [("b", b) for b in blocks if b is not cap and id(b) not in used]
            items += [("g", g) for g in gfx]
            cand = []
            for kind, it in items:
                r = it.rect if kind == "b" else it
                if _overlap_x(r, span) < 0.5 * max(r.width, 1):
                    continue
                if direction < 0 and r.y1 <= cap.rect.y0 + 2:
                    cand.append((cap.rect.y0 - r.y1, kind, it, r))
                elif direction > 0 and r.y0 >= cap.rect.y1 - 2:
                    cand.append((r.y0 - cap.rect.y1, kind, it, r))
            cand.sort(key=lambda c: c[0])
            region, got, edge = None, [], cap.rect.y0 if direction < 0 else cap.rect.y1
            for dist, kind, it, r in cand:
                gap = (edge - r.y1) if direction < 0 else (r.y0 - edge)
                if region is not None and gap > 28:
                    break
                if kind == "b":
                    if it.kind in ("heading", "caption") or (it.kind == "prose" and not inside_gfx(it)):
                        if region is None or not region.intersects(it.rect):
                            break
                    got.append(it)
                region = pymupdf.Rect(r) if region is None else region | r
                edge = min(edge, r.y0) if direction < 0 else max(edge, r.y1)
            return region, got

        first = -1 if word.startswith("fig") else 1
        region, got = gather(first)
        if region is None or region.height < 8:
            region, got = gather(-first)
        if region is None or region.height < 8:
            continue
        for b in got:
            used.add(id(b))
        regions.append((cap, region, word))
    return regions, used


# ───────────────────────── 인라인 글자 ─────────────────────────

# 문장 속 수식을 원본에서 잘라 인라인 그림으로 넣기 위한 문맥 (쪽마다 바꿈)
INLINE = {"on": False, "page": None, "pix": None, "dir": None, "n": 0, "body": 10.0, "dpi": 400}
SYMBOLS_RE = re.compile(r"[\d()\[\]{}=+\-−:;,.|/<>!'′∗·×≤≥≈∈∼→←⊂⊆∀∃∑∏∫…]+")


def _page_pix():
    if INLINE["pix"] is None:
        INLINE["pix"] = INLINE["page"].get_pixmap(dpi=INLINE["dpi"], alpha=True)
    return INLINE["pix"]


def crop_ink(r: pymupdf.Rect):
    """쪽 그림에서 r 영역을 잘라 투명한 여백을 깎음. 반환: (Pixmap, 실제 잉크 영역 pt) 또는 None"""
    import numpy as np
    pix = _page_pix()
    k = INLINE["dpi"] / 72
    ir = pymupdf.IRect(int(r.x0 * k), int(r.y0 * k), int(r.x1 * k) + 1, int(r.y1 * k) + 1) & pix.irect
    if ir.is_empty:
        return None
    sub = pymupdf.Pixmap(pix.colorspace, ir, pix.alpha)
    sub.copy(pix, ir)
    a = np.frombuffer(sub.samples, dtype=np.uint8).reshape(sub.height, sub.width, sub.n)[:, :, -1]
    rows, cols = np.where(a.max(axis=1) > 8)[0], np.where(a.max(axis=0) > 8)[0]
    if not len(rows):
        return None
    t = pymupdf.IRect(ir.x0 + int(cols[0]), ir.y0 + int(rows[0]), ir.x0 + int(cols[-1]) + 1, ir.y0 + int(rows[-1]) + 1)
    tight = pymupdf.Pixmap(pix.colorspace, t, pix.alpha)
    tight.copy(pix, t)
    return tight, pymupdf.Rect(t.x0 / k, t.y0 / k, t.x1 / k, t.y1 / k)


def inline_math_md(pieces, base, msize, alt):
    r = pymupdf.Rect(pieces[0]["bbox"])
    for pc in pieces[1:]:
        r |= pc["bbox"]
    # 글꼴 상자가 큰 기호(∫, ∼)가 위아래 줄을 침범하지 않게 줄 높이로 제한
    r = pymupdf.Rect(r.x0 - 0.4, max(r.y0, base - 0.98 * msize), r.x1 + 0.4, min(r.y1, base + 0.34 * msize))
    got = crop_ink(r & INLINE["page"].rect)
    if got is None:
        return esc(alt)
    pix, ink = got
    INLINE["n"] += 1
    name = f"m{INLINE['n']}.png"
    pix.save(INLINE["dir"] / name)
    body = INLINE["body"]
    pad_l, pad_r = (ink.x0 - r.x0) / body, (r.x1 - ink.x1) / body
    style = f"height:{ink.height / body:.2f}em;vertical-align:{-(ink.y1 - base) / body:.2f}em"
    if pad_l > 0.08 or pad_r > 0.08:
        style += f";margin:0 {max(pad_r, 0):.2f}em 0 {max(pad_l, 0):.2f}em"
    alt = esc(alt).replace("\n", " ")
    return f'![{alt}](img/{name}){{.im style="{style}"}}'


def _pieces(spans, msize):
    """글자 조각: 공백 / 공백 아닌 덩어리로 나눔 (스타일은 원래 span에서)"""
    out = []
    for s in spans:
        cur = None
        for ch in s.get("chars") or [{"c": s["text"], "bbox": s["bbox"]}]:
            sp = ch["c"].isspace()
            if cur is None or cur["space"] != sp:
                cur = {"span": s, "space": sp, "text": "", "bbox": pymupdf.Rect(ch["bbox"]), "chars": []}
                out.append(cur)
            cur["text"] += ch["c"]
            cur["bbox"] |= ch["bbox"]
            cur["chars"].append(ch)
    # 글자 사이가 벌어졌는데 공백 글자가 없으면 공백 넣기
    res = []
    for pc in out:
        if res and not pc["space"] and not res[-1]["space"] and pc["span"] is not res[-1]["span"] \
                and pc["bbox"].x0 - res[-1]["bbox"].x1 > 0.18 * pc["span"]["size"]:
            res.append({"span": pc["span"], "space": True, "text": " ", "bbox": pymupdf.Rect(pc["bbox"])})
        res.append(pc)
    for pc in res:
        if any(0xFB00 <= ord(c) <= 0xFB06 for c in pc["text"]):
            pc["text"] = unicodedata.normalize("NFKC", pc["text"])
    return res


def _style(s, msize, base):
    small = s["size"] < msize * 0.85
    dy = s["origin"][1] - base
    if small and dy < -0.12 * msize:
        return "sup"
    if small and dy > 0.08 * msize:
        return "sub"
    if s["mono"]:
        return "mono"
    if s["bold"] and s["italic"]:
        return "bi"
    if s["bold"]:
        return "b"
    if s["italic"] or (s["mathit"] and re.fullmatch(r"[A-Za-z]+", s["text"].strip())):
        return "i"
    return ""


def line_markup(ln, body):
    spans = ln["spans"]
    main = Counter()
    for s in spans:
        if not MATH_FONT_RE.search(s["font"]):
            main[(round(s["size"], 1), round(s["origin"][1], 1))] += len(s["text"])
    if not main:
        for s in spans:
            main[(round(s["size"], 1), round(s["origin"][1], 1))] += len(s["text"])
    msize, base = main.most_common(1)[0][0]

    # 겹쳐 찍힌 글자(각주 기호 중복 등) 버리기
    kept, x1 = [], None
    for s in spans:
        if x1 is not None and s["bbox"][0] < x1 - 0.5 * s["size"] and s["text"].strip():
            continue
        kept.append(s)
        if s["text"].strip():
            x1 = max(x1 or 0, s["bbox"][2])
    pieces = _pieces(kept, msize)

    # 낱말(공백으로 나뉜 덩어리) 단위로 수식인지 판단
    words, cur = [], []
    for pc in pieces:
        if pc["space"]:
            if cur:
                words.append(cur); cur = []
            words.append([pc])
        else:
            cur.append(pc)
    if cur:
        words.append(cur)

    nonsp = [s for s in kept if s["text"].strip()]
    tot = sum(len(s["text"].strip()) for s in nonsp) or 1
    line_bold = sum(len(s["text"].strip()) for s in nonsp if s["bold"]) / tot > 0.6
    line_italic = sum(len(s["text"].strip()) for s in nonsp if s["italic"]) / tot > 0.6

    def kind(w):
        if w[0]["space"]:
            return "space"
        txt = "".join(pc["text"] for pc in w)
        mpcs = [pc for pc in w if MATH_FONT_RE.search(pc["span"]["font"])]
        if mpcs:
            plain = re.sub(r"[^A-Za-z]", "", "".join(pc["text"] for pc in w if pc not in mpcs))
            if len(plain) >= 2 and all(pc["span"]["size"] < msize * 0.85 and _style(pc["span"], msize, base) == "sup"
                                       for pc in mpcs):
                return "text"                      # 저자 이름 뒤 위첨자 기호 (Guo∗†)
            return "math"
        smalls = [pc for pc in w if pc["span"]["size"] < msize * 0.85]
        if smalls and 0 < len("".join(pc["text"] for pc in w if pc not in smalls).strip()) <= 2:
            return "math"                          # x₁, β², 𝐱_t 같은 첨자 붙은 짧은 기호
        if SYMBOLS_RE.fullmatch(txt):
            return "sym"
        core = re.sub(r"[^\w]", "", txt)
        st = w[0]["span"]
        if len(core) == 1 and core.isalpha() and ((st["bold"] and not line_bold) or (st["italic"] and not line_italic)):
            return "math"                          # 굵은 벡터 I, 기울인 변수 x
        return "text"

    kinds = [kind(w) for w in words]
    out = []
    i, n = 0, len(words)
    while i < n:
        if INLINE["on"] and kinds[i] == "math":
            j, last_math = i, i
            while j + 1 < n and kinds[j + 1] in ("space", "math", "sym"):
                j += 1
                if kinds[j] == "math":
                    last_math = j
                elif kinds[j] == "sym" and not re.fullmatch(r"[.,;:]", "".join(pc["text"] for pc in words[j])):
                    last_math = j if j + 1 < n and kinds[j + 1] != "text" else last_math
            grp = [dict(pc) for w in words[i:last_math + 1] for pc in w if not pc["space"]]
            alt = "".join(pc["text"] for w in words[i:last_math + 1] for pc in w).strip()
            tail = ""
            lastp = grp[-1]
            while len(lastp["chars"]) > 1 and lastp["chars"][-1]["c"] in ".,;:":
                tail = lastp["chars"][-1]["c"] + tail
                lastp["chars"] = lastp["chars"][:-1]
                lastp["bbox"] = pymupdf.Rect(lastp["chars"][0]["bbox"])
                for ch in lastp["chars"][1:]:
                    lastp["bbox"] |= ch["bbox"]
                alt = alt[:-1]
            out.append(("raw", inline_math_md(grp, base, msize, alt) + tail))
            i = last_math + 1
            continue
        for pc in words[i]:
            st = "space" if pc["space"] else _style(pc["span"], msize, base)
            if st != "space" and len(out) >= 2 and out[-1][0] == "space" and out[-2][0] == st \
                    and st in ("b", "bi", "i"):
                sp = out.pop()
                out[-1] = (st, out[-1][1] + sp[1])
            if out and out[-1][0] == st:
                out[-1] = (st, out[-1][1] + pc["text"])
            else:
                out.append((st, pc["text"]))
        i += 1

    wrap = {"b": "**", "bi": "***", "i": "*", "": ""}
    res = []
    for st, t in out:
        if st in ("raw", "space"):
            res.append(t if st == "raw" else " "); continue
        core = t.strip()
        if not core:
            res.append(" "); continue
        if st == "sup":
            res.append("^" + esc(core).replace(" ", "\\ ") + "^")
        elif st == "sub":
            res.append("~" + esc(core).replace(" ", "\\ ") + "~")
        elif st == "mono":
            res.append("`" + core.replace("`", "'") + "`")
        else:
            res.append(wrap[st] + esc(re.sub(r"\s+", " ", core)) + wrap[st])
    return re.sub(r" {2,}", " ", "".join(res))


def join_lines(lines, body):
    text = ""
    for ln in lines:
        t = line_markup(ln, body).strip()
        m1, m2 = re.search(r"-(\*{1,3})$", text), re.match(r"^(\*{1,3})(?=[a-z])", t)
        if m1 and m2 and m1.group(1) == m2.group(1):       # **mem-** + **ory** → **memory**
            text, t = text[: -len(m1.group(1))], t[len(m2.group(1)):]
        if not text:
            text = t
        elif text.endswith("-"):
            text = dehyphen(text, t)
        else:
            text += " " + t
    return re.sub(r"\s{2,}", " ", text).strip()


CODE_PUNCT = re.compile(r"[;{}()=\[\]<>*&|#/]|^\s*(if|for|while|return|int|char|void|fn|let|struct|def)\b")


def _is_mono_line(ln) -> bool:
    """고정폭 글자가 대부분인 줄. 연산자만 수식 글꼴로 찍힌 코드(= · ( ))도 있어 수식 글꼴은 따로 셈"""
    tot = mono = mathc = 0
    for i, s in enumerate(ln["spans"]):
        if i == 0 and not s["mono"] and re.fullmatch(r"\s*\d{1,3}\s*", s["text"]) and len(ln["spans"]) > 1:
            continue                              # 코드 목록의 줄 번호
        n = len(s["text"].replace(" ", ""))
        tot += n
        if s["mono"]:
            mono += n
        elif MATH_FONT_RE.search(s["font"]):
            mathc += n
    return tot > 0 and mono / max(tot - mathc, 1) >= 0.8 and mono / tot >= 0.5


def code_line_text(ln, x0, charw):
    """고정폭 줄을 들여쓰기·낱말 간격을 살려 글자로. x0: 코드 덩어리의 왼쪽 끝"""
    out, cur_x = "", x0
    for s in ln["spans"]:
        for ch in s.get("chars", []):
            c = ch["c"]
            if c == " ":
                continue
            gap = round((ch["bbox"][0] - cur_x) / charw)
            if gap > 0:
                out += " " * gap
            elif out and not out.endswith(" ") and ch["bbox"][0] - cur_x > 0.25 * charw:
                out += " "
            out += c
            cur_x = max(cur_x, ch["bbox"][2])
    return out.rstrip()


def block_runs(b: Block):
    """덩어리를 코드 줄 묶음과 글 줄 묶음으로 나눔. 반환: [("code"|"text", lines)]"""
    flags = [_is_mono_line(ln) for ln in b.lines]
    if not any(flags):
        return [("text", b.lines)]
    runs = []
    for ln, f in zip(b.lines, flags):
        k = "code" if f else "text"
        if runs and runs[-1][0] == k:
            runs[-1][1].append(ln)
        else:
            runs.append((k, [ln]))
    out = []
    for k, lines in runs:
        if k == "code":
            txt = " ".join("".join(s["text"] for s in ln["spans"]) for ln in lines)
            if re.search(r"https?:|www\.|@\w+\.\w", txt):      # 고정폭으로 쓴 주소
                k = "text"
            # 글 속에 고정폭 낱말이 한 줄을 채운 경우는 코드가 아님: 2줄 이상이거나 코드 기호가 있어야
            elif not (len(lines) >= 2 and CODE_PUNCT.search(txt)) and not (
                    len(lines) == 1 and len(runs) == 1 and CODE_PUNCT.search(txt) and len(txt) < 120):
                k = "text"
        if out and out[-1][0] == k == "text":
            out[-1][1].extend(lines)
        else:
            out.append((k, list(lines)))
    return out


def code_block_md(lines) -> str:
    chars = [ch for ln in lines for s in ln["spans"] if s["mono"] for ch in s.get("chars", []) if ch["c"].strip()]
    ws = sorted(ch["bbox"][2] - ch["bbox"][0] for ch in chars)
    charw = ws[len(ws) // 2] if ws else 5.0
    x0 = min(ln["bbox"].x0 for ln in lines)
    body = "\n".join(code_line_text(ln, x0, charw) for ln in lines)
    return "```\n" + body.replace("```", "'''") + "\n```"


def block_paragraphs(b: Block, body):
    """덩어리 하나를 문단·목록 항목·코드 블록으로. 글머리표 줄은 새 항목으로."""
    out = []
    for k, lines in block_runs(b):
        if k == "code":
            out.append(code_block_md(lines))
        else:
            out += _text_paragraphs(lines, body)
    return out


def _text_paragraphs(lines, body):
    groups, cur = [], []
    for ln in lines:
        raw = "".join(s["text"] for s in ln["spans"]).strip()
        if BULLET_RE.match(raw) and cur:
            groups.append(cur); cur = []
        cur.append(ln)
    if cur:
        groups.append(cur)
    out = []
    for g in groups:
        t = join_lines(g, body)
        if BULLET_RE.match(t):
            t = "- " + BULLET_RE.sub("", t)
        elif re.match(r"^\d+\.\s", t):
            t = t.replace(".", "\\.", 1)
        elif t.startswith(("#", "|", ">", "+ ", "- ", ":")):
            t = "\\" + t
        out.append(t)
    return out


# ───────────────────────── 그리기 ─────────────────────────

def render_float(page, rect, stem: Path, dpi=200, max_px=1400) -> str:
    """그림·표 영역을 그림 파일로. 사진은 JPEG, 선·글자 위주는 PNG 중 작은 쪽. 반환: 파일 이름"""
    pad = 2
    r = pymupdf.Rect(rect.x0 - pad, rect.y0 - pad, rect.x1 + pad, rect.y1 + pad) & page.rect
    dpi = min(dpi, int(max_px / max(r.width, 1) * 72))
    pix = page.get_pixmap(clip=r, dpi=dpi)
    png, jpg = pix.tobytes("png"), pix.tobytes("jpeg", jpg_quality=82)
    ext, data = ("jpg", jpg) if len(jpg) < len(png) * 0.6 else ("png", png)
    path = stem.with_suffix("." + ext)
    path.write_bytes(data)
    return path.name


def render_eq(page, rect, path: Path, dpi=400):
    """수식 영역을 배경이 투명한 고해상도 PNG로 (다크 테마에서는 앱이 색을 뒤집음).
    SVG는 페이지 전체 글리프가 딸려 와서 수식 하나에 수백 KB가 되어 쓰지 않음."""
    pad = 1.5
    r = pymupdf.Rect(rect.x0 - pad, rect.y0 - pad, rect.x1 + pad, rect.y1 + pad) & page.rect
    page.get_pixmap(clip=r, dpi=dpi, alpha=True).save(path)
    return r


# ───────────────────────── 전체 ─────────────────────────

def order_elements(elems, page_rect):
    """띠(band) 단위 2단 정렬. elems: [(rect, payload)]"""
    mid = page_rect.width / 2
    tol = page_rect.width * 0.04
    full, left, right = [], [], []
    for e in elems:
        r = e[0]
        if r.x0 < mid - tol and r.x1 > mid + tol:
            full.append(e)
        elif (r.x0 + r.x1) / 2 < mid:
            left.append(e)
        else:
            right.append(e)
    if not right:                                   # 1단 페이지
        return sorted(elems, key=lambda e: (round(e[0].y0), e[0].x0))
    full.sort(key=lambda e: e[0].y0)
    out, prev = [], -1e9
    bounds = [f[0].y0 for f in full] + [1e9]
    for k, ylim in enumerate(bounds):
        def inband(e):
            cy = (e[0].y0 + e[0].y1) / 2
            return prev <= cy < ylim
        out += sorted([e for e in left if inband(e)], key=lambda e: e[0].y0)
        out += sorted([e for e in right if inband(e)], key=lambda e: e[0].y0)
        if k < len(full):
            out.append(full[k]); prev = full[k][0].y1 - 1
    seen = {id(e) for e in out}
    out += [e for e in elems if id(e) not in seen]      # 혹시 빠진 것
    return out


def _side(r, page_rect):
    mid, tol = page_rect.width / 2, page_rect.width * 0.04
    if r.x0 < mid - tol and r.x1 > mid + tol:
        return "F"
    return "L" if (r.x0 + r.x1) / 2 < mid else "R"


def group_display_math(blocks, body, page_rect):
    """∑·∏의 위아래 첨자, 식 번호, 왼쪽 변처럼 따로 떨어진 조각을 같은 높이 띠 기준으로 한 수식으로 묶음"""
    out, taken = [], set()
    for mb in sorted([b for b in blocks if b.kind == "math"], key=lambda b: b.rect.y0):
        if id(mb) in taken:
            continue
        group, R = [mb], pymupdf.Rect(mb.rect)
        side = _side(R, page_rect)
        changed = True
        while changed:
            changed = False
            for b in blocks:
                if id(b) in taken or b in group or b.kind in ("heading", "caption"):
                    continue
                if b.kind == "prose" and len(b.lines) > 1:
                    continue
                if len(re.findall(r"[A-Za-z]{3,}", " ".join(
                        s["text"] for ln in b.lines for s in ln["spans"] if not MATH_FONT_RE.search(s["font"])))) >= 6:
                    continue
                sb = _side(b.rect, page_rect)
                if side != "F" and sb != "F" and sb != side:
                    continue
                if b.rect.y0 < R.y1 + 0.3 * body and b.rect.y1 > R.y0 - 0.3 * body:
                    if b.kind == "prose":      # 한 줄 본문은 수식 띠와 거의 겹칠 때만
                        ov = min(b.rect.y1, R.y1) - max(b.rect.y0, R.y0)
                        if ov < 0.6 * b.rect.height:
                            continue
                    group.append(b); R |= b.rect; changed = True
        for b in group:
            taken.add(id(b))
        lines = sorted([ln for b in group for ln in b.lines], key=lambda l: (l["bbox"].y0, l["bbox"].x0))
        nb = Block(R, lines, mb.page)
        nb.kind = "math"
        out.append(nb)
    return [b for b in blocks if id(b) not in taken] + out


def split_refs(lines, body):
    """참고문헌 줄 흐름 → 항목 목록. [n] 번호, 내어쓰기, 항목 사이 간격 순으로 판단."""
    if not lines:
        return []
    texts = ["".join(s["text"] for s in ln["spans"]).strip() for ln in lines]
    numbered = sum(1 for t in texts if re.match(r"^\[\d{1,3}\]", t)) >= 3
    # 단마다 왼쪽 끝 위치
    lefts = {}
    for ln in lines:
        key = round(ln["bbox"].x0 / 40)
        lefts.setdefault(key, []).append(ln["bbox"].x0)
    xs = sorted(ln["bbox"].x0 for ln in lines)

    def col_left(x):
        near = [v for v in xs if abs(v - x) < 30]
        return min(near) if near else x
    hanging = sum(1 for ln in lines if ln["bbox"].x0 > col_left(ln["bbox"].x0) + 4) > len(lines) * 0.3
    pitches = [b["bbox"].y0 - a["bbox"].y0 for a, b in zip(lines, lines[1:])
               if 0 < b["bbox"].y0 - a["bbox"].y0 < body * 3]
    pitches.sort()
    pitch = pitches[len(pitches) // 3] if pitches else body * 1.2
    entries = []
    for i, ln in enumerate(lines):
        t = texts[i]
        if not entries:
            entries.append([ln]); continue
        prev = lines[i - 1]
        dy = ln["bbox"].y0 - prev["bbox"].y0
        jumped = dy < 0 or dy > body * 3              # 단·쪽이 바뀜
        if numbered:
            new = bool(re.match(r"^\[\d{1,3}\]", t))
        elif hanging:
            new = ln["bbox"].x0 <= col_left(ln["bbox"].x0) + 2
        elif jumped:
            prev_t = texts[i - 1]
            new = prev_t.endswith(".") and bool(re.match(r"^[A-ZÀ-Ž][^\s,]*,? ", t))
        else:
            new = dy > pitch * 1.25
        if new:
            entries.append([ln])
        else:
            entries[-1].append(ln)
    return entries


def pick_title(blocks, body, page_rect):
    """첫 쪽 위쪽 절반에서 가장 큰 글씨 덩어리 (본문의 1.15배 이상). 바로 밑에 붙은 같은 크기 덩어리도 제목."""
    def ok(b):
        t = b.text
        return (b.rect.y0 < page_rect.height * 0.5 and 8 <= len(t) <= 300
                and b.kind not in ("caption", "math") and b.size >= body * 1.15
                and t.lower().strip(" .:") not in KNOWN_HEADINGS and not re.match(r"\d{1,2}(\.\d+)*\.?\s", t)
                and not re.search(r"(?i)conference|proceedings|symposium|workshop|journal|vol\.|arxiv|preprint", t))
    cands = [b for b in blocks if ok(b)]
    if not cands:
        return []
    top = max(cands, key=lambda b: (round(b.size, 1), -b.rect.y0))
    out = [top]
    near = [b for b in cands if b is not top and abs(b.size - top.size) < max(1.0, top.size * 0.08)]
    grown = True
    while grown:                     # 위아래로 붙은 같은 크기 줄을 제목에 더함
        grown = False
        lo, hi = min(b.rect.y0 for b in out), max(b.rect.y1 for b in out)
        for b in near:
            if b in out:
                continue
            if (-1 <= b.rect.y0 - hi < top.size * 1.2 or -1 <= lo - b.rect.y1 < top.size * 1.2) \
                    and any(_overlap_x(b.rect, o.rect) > 0 for o in out):
                out.append(b); grown = True
    return sorted(out, key=lambda b: b.rect.y0)


def _drop_prefix(ln, k):
    """줄 앞의 글자 k개를 지움 (span 글자와 chars를 함께)"""
    for sp in ln["spans"]:
        if k <= 0:
            break
        n = min(k, len(sp["text"]))
        sp["text"] = sp["text"][n:]
        sp["chars"] = sp.get("chars", [])[n:]
        k -= n
    ln["spans"] = [sp for sp in ln["spans"] if sp["text"]]


def is_publisher_cover(page) -> bool:
    """ACM Digital Library 등이 앞에 붙이는 표지 쪽 (제목·인용 수·내려받기 정보만 있음)"""
    t = page.get_text()
    return ("Latest updates" in t and "dl.acm.org" in t) or \
        ("PDF Download" in t and "Citation in BibTeX" in t) or \
        ("Open access to the Proceedings" in t and "sponsored by" in t and len(t) < 2500)   # USENIX


def extract_static(pdf: Path, workdir: Path) -> Path:
    out_dir = workdir / "static"
    img_dir = out_dir / "img"
    img_dir.mkdir(parents=True, exist_ok=True)
    doc = pymupdf.open(pdf)
    raw = read_pages(doc)
    start = 1 if len(doc) > 1 and is_publisher_cover(doc[0]) else 0
    for i in range(start):
        raw[i] = []
    raw = drop_running(raw, [p.rect.height for p in doc])

    sizes = Counter()
    for blocks in raw:
        for _, lines in blocks:
            for ln in lines:
                for s in ln["spans"]:
                    if not MATH_FONT_RE.search(s["font"]):
                        sizes[round(s["size"], 1)] += len(s["text"].strip())
    body = sizes.most_common(1)[0][0] if sizes else 10.0
    fonts = Counter()
    for blocks in raw:
        for _, lines in blocks:
            for ln in lines:
                for s in ln["spans"]:
                    if abs(s["size"] - body) < 0.6:
                        fonts[_family(s["font"])] += len(s["text"].strip())
    body_font = fonts.most_common(1)[0][0] if fonts else ""

    # 본문 영역(좌우 여백)과 단 폭
    xs0, xs1 = [], []
    for blocks in raw:
        for r, lines in blocks:
            xs0.append(r.x0); xs1.append(r.x1)
    W = doc[0].rect.width
    colbox = pymupdf.Rect(min(xs0) if xs0 else 50, 0, max(xs1) if xs1 else W - 50, 0)
    widths = Counter(round(ln["bbox"].width / 10) * 10 for blocks in raw for _, ls in blocks for ln in ls
                     if len(ln["spans"]) and abs(round(ln["spans"][0]["size"], 1) - body) < 0.6)
    colw = widths.most_common(1)[0][0] if widths else colbox.width

    md: list[str] = []
    title_done = None       # 제목 줄의 md 위치
    roman_seen = False      # IEEE식 로마 숫자 절 번호
    unbold = False          # IEEE 초록(굵은 글씨) 이어지는 중
    in_refs = False
    refs_entries: list[list] = []
    n_eq = n_fig = 0
    stats = Counter()
    code_prev = None
    n_code = 0

    def code_md(lines, name=None):
        """코드 줄들을 원본 그대로 잘라 그림으로 (글자로 다시 짜 맞추면 들여쓰기·기호가 어색해짐).
        수식처럼 배경이 투명해서 다크 테마에서는 앱이 색을 뒤집음."""
        nonlocal n_code
        r = pymupdf.Rect(lines[0]["bbox"])
        for ln in lines[1:]:
            r |= ln["bbox"]
        if name is None:
            n_code += 1
            name = f"code{n_code}.png"
        rr = render_eq(page, r, img_dir / name, dpi=300)
        w = rr.width / body
        return name, f'::: code\n![](img/{name}){{style="width:{w:.2f}em"}}\n:::'

    def flush_refs():
        nonlocal refs_entries
        INLINE["on"] = False
        # 번호 [n]이 따로 떨어진 덩어리로 나오는 경우(IEEE): 같은 쪽·같은 단 안에서 같은 높이 줄끼리 합침
        merged, grp = [], []
        for ln in refs_entries + [None]:
            if grp and (ln is None or ln.get("grp") != grp[0].get("grp")):
                merged += merge_same_baseline(grp); grp = []
            if ln is not None:
                grp.append(ln)
        refs_entries = merged
        for entry in split_refs(refs_entries, body):
            md.append(join_lines(entry, body))
        INLINE["on"] = True
        refs_entries = []

    for pno, page in enumerate(doc):
        if pno < start:
            continue
        if pno > start and not in_refs:
            # 원본 PDF 쪽이 바뀌는 자리 (보이지 않음, 앱 오른쪽 위에 쪽 번호로 표시)
            md.append(f"::: {{.pg data-p={pno + 1} data-n={len(doc)}}}\n:::")
        blocks = []
        for r, lines in raw[pno]:
            # 문단 덩어리 맨 앞에 붙은 절 제목 줄 떼어 내기 ("2.1 Benchmarks…" + 본문)
            if len(lines) > 1:
                head = Block(lines[0]["bbox"], lines[:1], pno)
                if classify(head, body, colw, body_font) == "heading" and head.font != Block(r, lines[1:], pno).font:
                    blocks.append(head)
                    lines = lines[1:]
                    r = pymupdf.Rect(lines[0]["bbox"])
                    for ln in lines[1:]:
                        r |= ln["bbox"]
            blocks.append(Block(r, lines, pno))
        for b in blocks:
            b.kind = classify(b, body, colw, body_font)
        if pno == start:
            tbs = pick_title(blocks, body, page.rect)
            for tb in tbs:
                tb.kind = "title"
            # 제목과 첫 절(Abstract 등) 사이에서 "제목"으로 잡힌 큰 글씨 = 저자·소속 줄
            if tbs:
                first_sec = min([b.rect.y0 for b in blocks if b.kind == "heading" and (
                    NUMBERED_HEADING.match(b.text) or ROMAN_HEADING.match(b.text)
                    or b.text.lower().strip(" .:") in KNOWN_HEADINGS)] or [1e9])
                for b in blocks:
                    if b.kind == "heading" and tbs[-1].rect.y1 <= b.rect.y0 < first_sec:
                        b.kind = "other"
        INLINE.update(on=True, page=page, pix=None, dir=img_dir, body=body)
        if in_refs:
            for b in blocks:          # 참고문헌 구역에서는 캡션·수식 판단을 끔
                if b.kind not in ("heading",):
                    b.kind = "ref"
        blocks = group_display_math(blocks, body, page.rect)
        gfx = graphics_rects(page)
        regions, used = find_float_regions(blocks, gfx, page.rect, colbox)
        region_rects = [r for _, r, _ in regions]

        elems = []
        for cap, r, word in regions:
            elems.append((r | cap.rect, ("float", cap, r, word)))
        for b in blocks:
            if id(b) in used or b.kind == "caption" and any(b is c for c, _, _ in regions):
                continue
            if any((b.rect & rr).get_area() > 0.6 * max(b.rect.get_area(), 1) for rr in region_rects):
                continue
            elems.append((b.rect, ("block", b)))
        # 캡션 없는 큰 그림
        rasters = [pymupdf.Rect(i["bbox"]) for i in page.get_image_info()]
        for g in gfx:
            if g.width > 80 and g.height > 50 and not any(g.intersects(rr) for rr in region_rects):
                # 스캔한 옛 논문: 쪽 전체를 덮는 사진 위에 글자 층이 얹혀 있음 → 그림으로 자르지 않음
                scan_bg = g.get_area() > 0.6 * page.rect.get_area() and any(
                    (g & r).get_area() > 0.8 * g.get_area() for r in rasters)
                if not scan_bg and not any(b.kind == "prose" and g.intersects(b.rect) for b in blocks):
                    elems.append((g, ("image", g)))
                    region_rects.append(g)
        elems = [e for e in elems if not (e[1][0] == "block" and e[1][1].kind != "prose"
                                          and any(e[0] in rr or (e[0] & rr).get_area() > 0.6 * max(e[0].get_area(), 1)
                                                  for rr in region_rects if rr is not e[0]))]
        ordered = order_elements(elems, page.rect)

        # 이어지는 수식 덩어리 합치기
        merged = []
        for e in ordered:
            p = e[1]
            if p[0] == "block" and p[1].kind == "math" and merged and merged[-1][1][0] == "math":
                prev_r = merged[-1][0]
                if e[0].y0 - prev_r.y1 < body * 1.6 and _overlap_x(e[0], prev_r) > 0:
                    merged[-1] = (prev_r | e[0], ("math", merged[-1][1][1] + [p[1]]))
                    continue
            if p[0] == "block" and p[1].kind == "math":
                merged.append((e[0], ("math", [p[1]])))
            else:
                merged.append(e)

        for rect, p in merged:
            kind = p[0]
            if kind == "float":
                _, cap, r, word = p
                n_fig += 1
                name = render_float(page, r, img_dir / f"p{pno + 1}-{n_fig}")
                cap_txt = join_lines(cap.lines, body)
                if word.startswith("fig"):
                    md += [f"![](img/{name})", cap_txt]
                else:
                    md += [cap_txt, f"![](img/{name})"]
                stats[word] += 1
            elif kind == "image":
                n_fig += 1
                name = render_float(page, p[1], img_dir / f"p{pno + 1}-{n_fig}")
                md.append(f"![](img/{name})")
                stats["image"] += 1
            elif kind == "math":
                n_eq += 1
                lines = [ln for b in p[1] for ln in b.lines]
                num = None
                body_rect = None
                grp = pymupdf.Rect(rect)
                for ln in lines:            # 오른쪽 끝의 식 번호 "(3)"은 그림에서 빼고 글자로
                    for i, sp in enumerate(ln["spans"]):
                        rightmost = i == len(ln["spans"]) - 1
                        if rightmost and re.fullmatch(r"\s*\(\d{1,3}[a-z]?\)\s*", sp["text"]) \
                                and sp["bbox"][0] > (grp.x0 + grp.x1) / 2:
                            num = sp["text"].strip()
                            continue
                        if not sp["text"].strip():
                            continue
                        r0 = pymupdf.Rect(sp["bbox"])
                        body_rect = r0 if body_rect is None else body_rect | r0
                if body_rect is None:
                    continue
                name = f"eq{n_eq}.png"
                r = render_eq(page, body_rect, img_dir / name)
                w_em = r.width / body
                numtxt = f"[{num}]{{.eqnum}}" if num else ""
                md.append(f'::: eq\n![](img/{name}){{style="width:max(min({w_em:.2f}em,100%),{w_em * 0.75:.2f}em)"}}{numtxt}\n:::')
                stats["math"] += 1
            else:
                b = p[1]
                if b.kind == "title":
                    INLINE["on"] = False
                    t = re.sub(r"[*`^~]|\\(?=.)", "", join_lines(b.lines, body)).strip()
                    INLINE["on"] = True
                    if title_done is not None:  # 제목이 여러 덩어리로 나뉜 경우
                        md[title_done] += " " + t
                    else:
                        md.append("# " + t); title_done = len(md) - 1
                    continue
                if b.kind == "heading":
                    unbold = False
                    INLINE["on"] = False
                    t = re.sub(r"[*`^~]|\\(?=.)", "", join_lines(b.lines, body)).strip()
                    INLINE["on"] = True
                    low = re.sub(r"^[\dA-H.]+\s+", "", t).lower().strip(" .:")
                    if in_refs:
                        flush_refs()
                    in_refs = low in ("references", "bibliography")
                    m = NUMBERED_HEADING.match(t)
                    rm = ROMAN_HEADING.match(t)
                    if rm:
                        roman_seen, level = True, 2
                        m = rm
                    elif m and not t.lower().strip(" .:") in KNOWN_HEADINGS:
                        level = 2 + m.group(1).count(".")
                        if roman_seen and re.fullmatch(r"[A-H]", m.group(1)) and not in_refs:
                            level = 3                  # IEEE: III. 아래 A.
                    else:
                        level = 2
                    if t.isupper() and len(t) > 3:
                        t = t.title() if not m else m.group(1) + ". " + m.group(2).title()
                    md.append("#" * min(level, 5) + " " + t)
                    stats["heading"] += 1
                    if in_refs:
                        for later in blocks:
                            if later.rect.y0 > b.rect.y0 or later.rect.x0 > b.rect.x1:
                                if later.kind != "heading":
                                    later.kind = "ref"
                    continue
                if in_refs or b.kind == "ref":
                    in_refs = True
                    side = _side(b.rect, page.rect)
                    for ln in b.lines:
                        ln["grp"] = (pno, side)
                    refs_entries += b.lines
                    continue
                if unbold and b.bold > 0.7:          # IEEE 초록의 다음 덩어리
                    for ln in b.lines:
                        for sp in ln["spans"]:
                            sp["bold"] = sp["italic"] = False
                elif unbold:
                    unbold = False
                ab = re.match(r"^\s*(Abstract|ABSTRACT)\s*[—–:.-]\s*",
                              "".join(sp["text"] for sp in b.lines[0]["spans"]))
                if ab and not in_refs and len(b.text) > 200:
                    # IEEE식 "Abstract—본문…" (굵은 글씨로 이어짐) → 제목 + 보통 글씨 문단
                    md.append("## Abstract")
                    _drop_prefix(b.lines[0], ab.end())
                    if b.bold > 0.7:
                        unbold = True
                        for ln in b.lines:
                            for sp in ln["spans"]:
                                sp["bold"] = sp["italic"] = False
                if re.fullmatch(r"\d{1,3}", b.text) and code_prev and code_prev["idx"] == len(md) - 1 \
                        and code_prev["page"] == pno:      # 코드 목록의 빈 줄 (줄 번호만 있음)
                    code_prev["lines"] += b.lines
                    _, md[-1] = code_md(code_prev["lines"], code_prev["name"])
                    continue
                for k, lines in block_runs(b):
                    if k != "code":
                        md += _text_paragraphs(lines, body)
                        continue
                    # 들여쓴 줄이 따로 떨어진 덩어리로 나오므로, 바로 앞 코드 블록에 이어 붙임
                    # (줄 끝 주석처럼 떨어져 나온 조각이 이미 그린 코드 영역 안에 있어도 이어 붙임)
                    if code_prev and code_prev["idx"] == len(md) - 1 and code_prev["page"] == pno and (
                            -1 <= lines[0]["bbox"].y0 - code_prev["lines"][-1]["bbox"].y1 < body * 2.5
                            or any(ln["bbox"].intersects(o["bbox"] | pymupdf.Rect(o["bbox"].x0, o["bbox"].y0, 1e4, o["bbox"].y1))
                                   for ln in lines for o in code_prev["lines"])):
                        code_prev["lines"] += lines
                        _, md[-1] = code_md(code_prev["lines"], code_prev["name"])
                    else:
                        name, t = code_md(lines)
                        md.append(t)
                        code_prev = {"idx": len(md) - 1, "page": pno, "lines": list(lines), "name": name}
                    stats["code"] += 1
                stats[b.kind] += 1
    flush_refs()

    text = "\n\n".join(md) + "\n"
    md_path = out_dir / (pdf.stem + ".md")
    md_path.write_text(text, encoding="utf-8")
    print(f"  · 정적 해석: 본문 글자 {body}pt, 절 {stats['heading']}, 수식 {stats['math']}, "
          f"그림 {stats['figure'] + stats['fig.'] + stats['image']}, 표 {stats['table']}, "
          f"알고리즘 {stats['algorithm']}")
    return md_path


if __name__ == "__main__":
    import sys
    import tempfile
    p = Path(sys.argv[1])
    out = Path(sys.argv[2]) if len(sys.argv) > 2 else Path(tempfile.mkdtemp())
    print(extract_static(p, out))
