#!/usr/bin/env python3
"""
paper2epub — 논문 PDF를 웹소설처럼 챕터별로 읽는 EPUB으로 바꿉니다.

모든 처리는 이 컴퓨터 안에서만 일어납니다.
  - PDF 해석: 정적 해석기 static_extract.py (기본, AI 모델 없음, 글꼴·좌표 규칙)
              스캔본(글자 정보가 없는 PDF)만 Marker로, 또는 PyMuPDF 단순 추출 (--engine fast)
  - EPUB 생성: pandoc (수식은 MathML로, 외부 서비스 호출 없음)
  - 논문 내용은 어디에도 업로드되지 않습니다.
    (Marker를 쓸 때만 첫 실행 때 AI 모델 파일을 '내려받기'만 합니다. --offline 으로 그 이후 네트워크 차단 가능)

사용법:
  python3 paper2epub.py 논문.pdf                 # 같은 폴더에 논문.epub 생성
  python3 paper2epub.py 논문1.pdf 논문2.pdf -o ~/Books
  python3 paper2epub.py ~/Papers -o ~/Books      # 폴더 안 PDF 전부
  python3 paper2epub.py 논문.pdf --engine marker # 스캔본 등에서 Marker 강제 (느림)
  python3 paper2epub.py 논문.pdf --engine fast   # PyMuPDF 단순 추출
  python3 paper2epub.py 논문.pdf --split 2       # 소절(3.1, 3.2...)까지 각각 한 챕터로
  python3 paper2epub.py 논문.pdf --engine marker --quality balanced  # Marker 수식·표가 깨질 때 (느림)
"""
from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
CSS_PATH = HERE / "reader.css"
FONTS_DIR = HERE / "fonts"   # Latin Modern (GUST Font License, 자유 배포 가능)

# 외부로 나가는 사용 통계 끄기 (모델 다운로드 자체는 막지 않음)
os.environ.setdefault("HF_HUB_DISABLE_TELEMETRY", "1")
os.environ.setdefault("DO_NOT_TRACK", "1")
os.environ.setdefault("TOKENIZERS_PARALLELISM", "false")

SPECIAL_SECTIONS = {
    "abstract", "references", "bibliography", "acknowledgements", "acknowledgments",
    "acknowledgement", "acknowledgment", "appendix", "appendices", "conclusion",
    "conclusions", "introduction", "related work", "supplementary material",
}


# ───────────────────────── 1단계: PDF → Markdown ─────────────────────────

def extract_with_marker(pdf: Path, workdir: Path, mode: str = "auto") -> Path:
    exe = _marker_exe()
    if not exe:
        sys.exit("marker_single 명령을 찾을 수 없어요. 설치: pip install marker-pdf  "
                 "(또는 --engine fast 로 빠른 모드 사용)")
    out = workdir / "marker"
    out.mkdir(parents=True, exist_ok=True)
    # 주의: --use_llm 옵션은 외부 LLM(API)을 부르므로 절대 넣지 않습니다.
    cmd = [exe, str(pdf), "--output_dir", str(out), "--output_format", "markdown"]
    if mode != "auto":
        # Mac(MPS)에서 auto는 'fast'. 수식이 엉망이면 'balanced'(느림, 수식·표 인식 강화)
        cmd += ["--mode", mode]
    print(f"  · Marker로 해석 중 (처음엔 모델 로딩 때문에 몇 분 걸릴 수 있어요)…")
    subprocess.run(cmd, check=True)
    mds = sorted(out.rglob("*.md"), key=lambda p: p.stat().st_size, reverse=True)
    if not mds:
        sys.exit("Marker가 Markdown을 만들지 못했어요.")
    return mds[0]


def extract_with_pymupdf(pdf: Path, workdir: Path) -> Path:
    try:
        import pymupdf4llm  # type: ignore
    except ImportError:
        sys.exit("pymupdf4llm이 없어요. 설치: pip install pymupdf4llm")
    out = workdir / "fast"
    img_dir = out / "img"
    img_dir.mkdir(parents=True, exist_ok=True)
    print("  · 빠른 모드(PyMuPDF)로 해석 중…")
    md = pymupdf4llm.to_markdown(
        str(pdf), write_images=True, image_path=str(img_dir),
        image_format="png", dpi=150,
    )
    # pymupdf4llm은 image_path를 그대로 경로에 넣으므로 md 기준 상대경로로 바꿈
    # macOS는 /var → /private/var 심볼릭 링크라 실제 경로를 먼저 치환해야 함
    for p in dict.fromkeys([str(img_dir.resolve()), str(img_dir)]):
        md = md.replace(p, "img")
    md_path = out / (pdf.stem + ".md")
    md_path.write_text(md, encoding="utf-8")
    return md_path


# ───────────────────────── 2단계: Markdown 정리 ─────────────────────────

FENCE_RE = re.compile(r"^(```|~~~)")
HEADING_RE = re.compile(r"^(#{1,6})\s+(.*?)\s*#*\s*$")


def _clean_heading_text(t: str) -> str:
    t = re.sub(r"<span[^>]*>\s*</span>", "", t)          # Marker 페이지 앵커
    t = re.sub(r"</?(b|strong|i|em)>", "", t)
    t = t.replace("**", "").replace("__", "")
    t = re.sub(r"^\*(.*)\*$", r"\1", t.strip())
    t = re.sub(r"\s+", " ", t).strip()
    return t


def _looks_like_section(text: str) -> bool:
    low = text.lower().strip(" .:")
    low = re.sub(r"^[0-9ivxIVX]+(\.[0-9]+)*\.?\s+", "", low)
    low = re.sub(r"^[a-z]\.?\s+", "", low) if len(low) > 3 else low
    return low in SPECIAL_SECTIONS


# ── 문단 이어 붙이기: PDF의 페이지·단(column) 경계에서 잘린 문단을 다시 합침 ──

TERMINAL_RE = re.compile(r"[.?!:;。]\s*([\"'”’)\]]*)\s*$")
FLOAT_START = ("![", "|", ">", "<img", "<figure", "<table", "$$", ":::")
CAPTION_RE = re.compile(r"^\**\s*(Table|Figure|Fig\.|Algorithm)\s*[A-Z]?\d+", re.I)
LIST_RE = re.compile(r"^\s*([-*+]|\d+[.)])\s+")


def _split_blocks(md: str) -> list[str]:
    """빈 줄로 블록을 나누되 코드/수식 블록 안의 빈 줄은 무시"""
    blocks, cur, in_fence, in_math = [], [], False, False
    for ln in md.splitlines():
        s = ln.strip()
        if FENCE_RE.match(s):
            in_fence = not in_fence
        elif not in_fence and s.count("$$") % 2 == 1:
            in_math = not in_math
        if not s and not in_fence and not in_math:
            if cur:
                blocks.append("\n".join(cur)); cur = []
        else:
            cur.append(ln)
    if cur:
        blocks.append("\n".join(cur))
    return blocks


def _plain(b: str) -> str:
    """마크업을 걷어낸 비교용 텍스트"""
    t = re.sub(r"</?\w+[^>]*>", "", b)
    t = re.sub(r"[*_`]", "", t)
    return re.sub(r"\s+", " ", t).strip()


def _kind(b: str) -> str:
    s = b.lstrip()
    if CAPTION_RE.match(s.lstrip("# ")):
        return "float"            # "## Table 10: ..." 처럼 제목으로 잘못 잡힌 캡션
    if s.startswith("#"):
        return "heading"
    if s.startswith(("```", "~~~")):
        return "float"
    if s.startswith("![") and re.sub(r"!\[(?:\\.|[^\]])*\]\([^)]*\)(\{[^}]*\})?", "", s).strip():
        return "text"             # 문장 속 수식 그림으로 시작하는 문단 (정적 변환기)
    if s.startswith(FLOAT_START) or CAPTION_RE.match(s):
        return "float"
    if LIST_RE.match(s):
        return "list"
    return "text"


def _is_display_math(b: str) -> bool:
    """문장 중간에 오는 수식: 문단을 합칠 때 뒤로 옮기면 읽는 순서가 깨지므로 그 자리에 둠"""
    s = b.lstrip()
    return s.startswith(("$$", "::: eq", "::: code", "```", "~~~"))


def _needs_continuation(a: str) -> bool:
    t = _plain(a)
    t = re.sub(r"(\[\d+(,\s*\d+)*\]|\d+)$", "", t).rstrip()  # 끝의 각주 번호 무시
    if t.endswith("-"):
        return True
    if TERMINAL_RE.search(t):
        return False
    return len(t) > 60          # 짧은 줄(굵은 소제목 등)은 그대로 둠


def _join(a: str, b: str) -> str:
    a, b = a.rstrip(), b.lstrip()
    m = re.search(r"(\S+)-$", a)
    if m and b[:1].islower():
        frag = m.group(1)
        if "-" in frag:              # state-of-the- + art → 하이픈 유지
            return a + b
        return a[:-1] + b            # infor- + mation → information
    return a + " " + b


# ── 웹소설식 나누기: 긴 문단을 1~3문장 덩어리로 ──

SPLIT_LEVEL = 0          # 0 = 챕터 나누지 않고 한 줄기로 쭉 (기본)
CHUNK_CHARS = 360        # 덩어리 하나의 목표 길이(글자 수). 0이면 나누지 않음
LINE_HEIGHT = 1.6

ABBREV = {"al", "e.g", "i.e", "fig", "figs", "eq", "eqs", "sec", "secs", "tab", "vs",
          "cf", "etc", "approx", "dr", "mr", "ms", "no", "nos", "resp", "inc", "ref",
          "refs", "ch", "vol", "pp", "p", "eqn", "thm", "def", "lem", "prop", "alg",
          "appx", "e.g.", "i.e.", "u.s", "st", "jr", "sr", "et"}


def split_sentences(text: str) -> list[str]:
    """수식($...$), 괄호, 굵은 글씨, 약어(et al., e.g., Fig.), 숫자(3.5) 안에서는 자르지 않음"""
    sents, start, depth, in_math, in_code = [], 0, 0, False, False
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if c == "\\":
            i += 2; continue
        if c == "`":
            in_code = not in_code
        elif c == "$" and not in_code:
            in_math = not in_math
        elif not (in_math or in_code):
            if c in "([":
                depth += 1
            elif c in ")]":
                depth = max(0, depth - 1)
            elif c in ".?!" and depth == 0:
                j = i + 1
                while j < n and text[j] in "\"'”’*_":
                    j += 1
                k = j
                while k < n and text[k] == " ":
                    k += 1
                if k > j and k < n:
                    nxt = text[k]
                    m = re.search(r"([A-Za-z][A-Za-z.]*)$", text[start:i])
                    word = m.group(1).lower() if m else ""
                    abbrev = c == "." and (word.rstrip(".") in ABBREV
                                           or (len(word) == 1 and text[i - 1].isupper()))
                    starts_ok = nxt.isupper() or nxt.isdigit() or nxt in "\"“($*_["
                    bold_open = text[start:j].count("**") % 2 == 1
                    if starts_ok and not abbrev and not bold_open:
                        sents.append(text[start:j].strip())
                        start = i = k
                        continue
        i += 1
    tail = text[start:].strip()
    if tail:
        sents.append(tail)
    return sents


def chunk_paragraph(text: str, max_chars: int) -> list[str]:
    if max_chars <= 0 or len(text) <= max_chars:
        return [text]
    sents = split_sentences(text)
    chunks, cur, count = [], "", 0
    for s in sents:
        if not cur:
            cur, count = s, 1
        elif ((len(cur) + 1 + len(s) <= max_chars and count < 3)
              or (len(s) < 80 and len(cur) + len(s) <= max_chars * 1.4)):
            cur, count = cur + " " + s, count + 1
        else:
            chunks.append(cur); cur, count = s, 1
    if cur:
        # 끝에 아주 짧은 덩어리가 남으면 앞에 붙임
        if chunks and len(cur) < 60:
            chunks[-1] += " " + cur
        else:
            chunks.append(cur)
    return chunks


REFS_NAMES = {"references", "bibliography", "reference", "works cited", "literature cited"}


def _is_refs_heading(b: str) -> bool:
    t = re.sub(r"\s*\{#[^}]*\}\s*$", "", b.strip())        # add_links가 붙인 {#sec-11}
    t = _plain(t.lstrip("# ")).lower().strip(" .:")
    t = re.sub(r"^[0-9ivx]+\.?\s+", "", t)
    return t in REFS_NAMES


def stitch_paragraphs(md: str) -> str:
    blocks = _split_blocks(md)

    # 1) 반복되는 머리말/꼬리말(학회명, 저널명, 페이지 표기) 제거
    def norm(b):
        return re.sub(r"\d+", "#", _plain(b)).lower()
    counts: dict[str, int] = {}
    for b in blocks:
        if _kind(b) == "text" and "\n" not in b.strip():
            counts[norm(b)] = counts.get(norm(b), 0) + 1
    running = {k for k, v in counts.items() if v >= 3 and 5 <= len(k) <= 150}
    blocks = [b for b in blocks
              if not (_kind(b) == "text" and norm(b) in running)
              and not re.fullmatch(r"\s*arXiv:\d{4}\.\d{4,5}(v\d+)?.*", _plain(b))
              and not re.fullmatch(r"(page\s*)?\d{1,3}(\s*(of|/)\s*\d{1,3})?", _plain(b), re.I)]

    # 2) 문단 안의 강제 줄바꿈과 줄 중간의 "top- k" 같은 끊김 정리
    def tidy(b):
        if _kind(b) != "text":
            return b
        b = re.sub(r"<br\s*/?>", " ", b)
        lines = [ln.strip() for ln in b.splitlines()]
        out = lines[0] if lines else ""
        for ln in lines[1:]:
            out = _join(out, ln)
        return re.sub(r"(?<=[A-Za-z0-9])- (?=[a-z0-9_])", "-", out)
    blocks = [tidy(b) for b in blocks]

    # 3) 페이지·단 경계에서 잘린 문단 합치기 (사이에 낀 그림·표·각주는 문단 뒤로)
    res, i, n = [], 0, len(blocks)
    in_refs = False
    while i < n:
        b = blocks[i]
        if _kind(b) == "heading":
            in_refs = _is_refs_heading(b)
        if _kind(b) != "text" or in_refs:      # 참고문헌 항목은 합치지 않음
            res.append(b); i += 1; continue
        cur, floats, j = b, [], i + 1
        while _needs_continuation(cur):
            k, fl = j, []
            while k < n and _kind(blocks[k]) == "float" and len(fl) < 15 and not _is_display_math(blocks[k]):
                fl.append(blocks[k]); k += 1
            if k < n and _kind(blocks[k]) == "text" and not blocks[k].lstrip().startswith("**"):
                cur = _join(cur, blocks[k]); floats += fl; j = k + 1
            else:
                break
        res.append(cur); res += floats; i = j

    # 4) 웹소설처럼 짧은 덩어리로 나누기
    if CHUNK_CHARS > 0:
        chunked, in_refs = [], False
        for b in res:
            if _kind(b) == "heading":
                in_refs = _is_refs_heading(b)
            if _kind(b) == "text" and "\n" not in b.strip() and not in_refs:
                chunked += chunk_paragraph(b.strip(), CHUNK_CHARS)
            else:
                chunked.append(b)
        res = chunked
    return "\n\n".join(res) + "\n"


# ── 하이퍼링크: 그림·표·절 참조, 인용 → 참고문헌, 맨 URL ──

PROTECT_RE = re.compile(
    r"(\$\$.*?\$\$|\$[^$\n]+\$|`[^`]*`|!?\[[^\]]*\]\([^)]*\)|\[[^\]]*\]\{[^}]*\}"
    r"|<[^>]+>|https?://\S+)", re.S)
NAME = r"[A-ZÀ-ÖØ-ÞĀ-Ž][A-Za-zÀ-ÖØ-öø-ž'’\-]+"
CITE_RE = re.compile(
    rf"(?P<name>{NAME})(?P<mid>(?:\s+et\s+al\.?|\s+(?:&|and)\s+{NAME})?)"
    r"(?P<sep>,?\s*\(?)(?P<year>(?:19|20)\d{2}[a-z]?)(?![\d])")
YEAR_RE = re.compile(r"(?<![\d.:/])((?:19|20)\d{2}[a-z]?)(?![\d]|\.\d)")
FIGREF_RE = re.compile(
    r"\b(?P<word>Tables?|Tab\.|Figures?|Figs?\.|Algorithms?|Alg\.)\s*(?P<num>[A-Z]?\d+[a-z]?)\b")
SECREF_RE = re.compile(
    r"(?P<word>\bSections?|\bSecs?\.|§|\bAppendix|\bAppendices|\bApp\.)\s*"
    r"(?P<num>[IVX]{1,5}(?:-[A-H])?(?![\w-])|(?:[A-Z]|\d+)(?:\.\d+)*)\b")   # IEEE: Section III-B
NUMCITE_RE = re.compile(r"(?<![\w\]])\\?\[(\d{1,3}(?:\s*[,–-]\s*\d{1,3})*)\\?\](?![(\[{])")


LABELCITE_RE = re.compile(r"\\\[([A-Z][^\[\]\n]{1,160}?)\\\]")


def _label_key(t: str) -> str:
    return re.sub(r"\s+", " ", t.replace("\\", "")).strip().lower()


def _fig_key(word: str) -> str:
    w = word.lower()
    return "tab" if w.startswith("tab") else "alg" if w.startswith("alg") else "fig"


def _subst_outside(text: str, fn) -> str:
    parts = PROTECT_RE.split(text)
    for i in range(0, len(parts), 2):     # 짝수 칸 = 보호되지 않은 일반 텍스트
        parts[i] = fn(parts[i])
    return "".join(parts)


def add_links(md: str) -> str:
    blocks = _split_blocks(md)
    sec_ids, cap_ids, ref_num, ref_ay, ref_label = {}, {}, {}, {}, {}
    after_refs = False

    # 1) 절 제목에 번호 id 달기: "3.2 Datasets" → #sec-3.2, 부록 "A Details" → #sec-A,
    #    IEEE식 "III. Design" → #sec-III, 그 아래 "B. Threat Model" → #sec-III-B
    roman = None
    for i, b in enumerate(blocks):
        if _kind(b) != "heading" or "{" in b:
            continue
        m = re.match(r"^(#+)\s+(.*)$", b.strip())
        if not m:
            continue
        hashes, text = m.groups()
        if _is_refs_heading(b):
            after_refs = True
        pat = r"^((?:[A-Z]|\d+)(?:\.\d+)*)\.?\s+\S" if after_refs else r"^(\d+(?:\.\d+)*)\.?\s+\S"
        pt = _plain(text)
        r = None if after_refs else re.match(r"^([IVX]{1,5})\.\s+\S", pt)
        sub = None if after_refs or not roman else re.match(r"^([A-H])\.\s+\S", pt)
        if r:
            roman = key = r.group(1)
        elif sub:
            key = f"{roman}-{sub.group(1)}"
        else:
            n = re.match(pat, pt)
            key = n.group(1) if n else None
        if key and key not in sec_ids:
            sid = "sec-" + key.replace(".", "-")
            sec_ids[key] = sid
            blocks[i] = f"{hashes} {text} {{#{sid}}}"

    # 2) 그림·표 캡션에 id 달기
    for i, b in enumerate(blocks):
        pb = _plain(b.lstrip().lstrip("#"))
        m = CAPTION_RE.match(pb)
        if not m:
            continue
        num = re.search(r"([A-Z]?\d+)", pb[m.start(1):m.end() + 3])
        word = m.group(1)
        if not num:
            continue
        key = (_fig_key(word), num.group(1))
        if key in cap_ids:
            continue
        cid = f"{key[0]}-{key[1]}"
        cap_ids[key] = cid
        prev = blocks[i - 1].strip() if i else ""
        if key[0] == "fig" and re.fullmatch(r"!\[[^\]]*\]\([^)]*\)", prev):
            blocks[i - 1] = prev + "{#" + cid + "}"      # 그림 자체로 이동
        else:
            body = blocks[i].lstrip().lstrip("#").lstrip()   # 제목으로 잘못 잡힌 캡션은 일반 문단으로
            blocks[i] = f"[]{{#{cid}}}" + body

    # 3) 참고문헌 항목에 id 달기
    in_refs, k = False, 0
    for i, b in enumerate(blocks):
        if _kind(b) == "heading":
            in_refs = _is_refs_heading(b); continue
        if not in_refs or _kind(b) not in ("text", "list"):
            continue
        body = LIST_RE.sub("", b.strip(), count=1)
        plain = _plain(body)
        if len(plain) < 15:
            continue
        num = re.match(r"^\\?\[(\d{1,3})\\?\]", plain)
        lab = None if num else re.match(r"^\\?\[([A-Z][^\[\]\\]{1,40}?)\\?\]", plain)
        k += 1
        rid = f"ref-{num.group(1)}" if num else f"ref-{k}"
        if num:
            ref_num[num.group(1)] = rid
        if lab:                                   # 옛 ACM식 꼬리표 [Bershad 93]
            ref_label.setdefault(_label_key(lab.group(1)), rid)
        years = YEAR_RE.findall(plain)
        if years:
            first_author = re.split(r",| and | & ", plain, maxsplit=1)[0]
            words = re.findall(NAME, first_author)
            for w in {words[0], words[-1]} if words else set():
                ref_ay.setdefault((w.lower(), years[-1]), rid)
                ref_ay.setdefault((w.lower(), years[-1].rstrip("abcdefgh")), rid)
        marker = b[: len(b) - len(b.lstrip())] + (LIST_RE.match(b.strip()).group(0) if LIST_RE.match(b.strip()) else "")
        blocks[i] = marker + f"[]{{#{rid}}}" + body

    # 4) 본문에서 참조를 링크로
    def link_text(t: str) -> str:
        def fig(m):
            cid = cap_ids.get((_fig_key(m.group("word")), m.group("num")))
            return f"[{m.group(0)}](#{cid})" if cid else m.group(0)

        def sec(m):
            sid = sec_ids.get(m.group("num"))
            return f"[{m.group(0)}](#{sid})" if sid else m.group(0)

        def numcite(m):
            def one(x):
                rid = ref_num.get(x.group(0))
                return f"[{x.group(0)}](#{rid})" if rid else x.group(0)
            inner = re.sub(r"\d{1,3}", one, m.group(1))
            return "\\[" + inner + "\\]" if inner != m.group(1) else m.group(0)

        def cite(m):
            name, mid, sep, year = m.group("name", "mid", "sep", "year")
            rid = ref_ay.get((name.lower(), year)) or ref_ay.get((name.lower(), year.rstrip("abcdefgh")))
            if not rid:
                return m.group(0)
            if "(" in sep:
                return f"[{name}{mid}](#{rid}){sep}[{year}](#{rid})"
            return f"[{name}{mid}{sep}{year}](#{rid})"

        def labelcite(m):
            parts = re.split(r"(\s*;\s*|\s*,\s*(?=[A-Z]))", m.group(1))
            out, hit = [], False
            for p_ in parts:
                rid = ref_label.get(_label_key(p_)) if p_.strip(" ;,") else None
                out.append(f"[{p_}](#{rid})" if rid else p_)
                hit = hit or bool(rid)
            return "\\[" + "".join(out) + "\\]" if hit else m.group(0)

        if ref_label:
            t = _subst_outside(t, lambda x: LABELCITE_RE.sub(labelcite, x))
        t = _subst_outside(t, lambda x: FIGREF_RE.sub(fig, x))
        t = _subst_outside(t, lambda x: SECREF_RE.sub(sec, x))
        if ref_num:
            t = _subst_outside(t, lambda x: NUMCITE_RE.sub(numcite, x))
        if ref_ay:
            t = _subst_outside(t, lambda x: CITE_RE.sub(cite, x))
        return t

    in_refs = False
    for i, b in enumerate(blocks):
        kd = _kind(b)
        if kd == "heading":
            in_refs = _is_refs_heading(b); continue
        if in_refs or kd not in ("text", "list", "float") or b.lstrip().startswith(("```", "|", "$$", "!")):
            continue
        blocks[i] = link_text(b)
    return "\n\n".join(blocks) + "\n"


def clean_markdown(md: str, fallback_title: str = "Paper") -> tuple[str, str | None]:
    """잡음 제거 + 제목 수준 정규화. (정리된 md, 추정 제목) 반환"""
    # 그림 속 글자 주석(pymupdf), 페이지 앵커, 빈 span 제거
    md = re.sub(r"<!--.*?-->", "", md, flags=re.S)
    md = re.sub(r"<span id=\"page-[^\"]*\"></span>", "", md)
    md = re.sub(r"<span[^>]*>\s*</span>", "", md)
    # 표 칸 안의 줄바꿈·밑줄 태그 정리 (EPUB에서 깨지기 쉬운 HTML)
    md = re.sub(r"<br\s*/?>", " ", md)
    md = re.sub(r"</?u>", "", md)

    lines = md.splitlines()
    out: list[str] = []
    in_fence = False
    in_math = False
    for ln in lines:
        s = ln.strip()
        if FENCE_RE.match(s):
            in_fence = not in_fence
        if not in_fence and s.count("$$") % 2 == 1:
            in_math = not in_math
        if not in_fence and not in_math:
            # 페이지 번호만 있는 줄 제거
            if re.fullmatch(r"\d{1,3}", s):
                continue
            # "**Abstract**" 처럼 굵은 글씨 한 줄짜리 섹션명은 제목으로 승격
            m = re.fullmatch(r"\*\*(.+?)\*\*\.?", s)
            if m and _looks_like_section(m.group(1)):
                ln = "## " + m.group(1)
        out.append(ln)

    out = stitch_paragraphs("\n".join(out)).splitlines()

    # 제목(heading) 수집
    heads = []  # (line_index, level, text)
    in_fence = False
    for i, ln in enumerate(out):
        if FENCE_RE.match(ln.strip()):
            in_fence = not in_fence
            continue
        if in_fence:
            continue
        m = HEADING_RE.match(ln)
        if m:
            text = _clean_heading_text(m.group(2))
            if not text:
                out[i] = ""
                continue
            heads.append([i, len(m.group(1)), text])

    title = None
    if heads:
        # 첫 제목이 그 수준에서 유일하고 본문 앞쪽에 있으면 논문 제목으로 봄
        first = heads[0]
        same_level = [h for h in heads if h[1] == first[1]]
        if len(same_level) == 1 and len(heads) > 1 and not _looks_like_section(first[2]):
            title = first[2]
            out[first[0]] = ""
            heads = heads[1:]

    if heads:
        # 챕터 수준 = 2번 이상 등장하는 가장 높은(숫자가 작은) 수준
        levels = sorted({h[1] for h in heads})
        chapter_level = next((lv for lv in levels
                              if sum(1 for h in heads if h[1] == lv) >= 2), levels[0])
        for h in heads:
            new_level = max(1, h[1] - chapter_level + 1) + (1 if SPLIT_LEVEL == 0 else 0)
            out[h[0]] = "#" * min(new_level, 6) + " " + h[2]

    # 첫 챕터 = 큰 논문 제목 + 저자(작게) + 초록 (Scholaread 첫 화면처럼)
    first_idx = heads[0][0] if heads else len(out)
    front = "\n".join(out[:first_idx]).strip()
    rest = out[first_idx:]
    if heads and heads[0][2].lower().strip(" .:") == "abstract":
        rest[0] = "## Abstract"          # 초록은 제목 챕터 안의 소제목으로
    shown_title = (title or fallback_title).replace("{", "(").replace("}", ")")
    head_block = ["# " + shown_title + " {.paper-title}", ""]
    if front:
        head_block += ["::: authors", front, ":::", ""]
    out = head_block + rest

    cleaned = "\n".join(out)
    cleaned = add_links(cleaned)
    cleaned = re.sub(r"\n{3,}", "\n\n", cleaned).strip() + "\n"
    return cleaned, title


# ───────────────────────── 3단계: Markdown → EPUB ─────────────────────────

def pandoc_major_version() -> int:
    exe = shutil.which("pandoc")
    if not exe:
        sys.exit("pandoc이 없어요. 설치: brew install pandoc")
    v = subprocess.run([exe, "--version"], capture_output=True, text=True).stdout
    m = re.search(r"pandoc\S*\s+(\d+)", v)
    return int(m.group(1)) if m else 2


def _spacing_css(folder: Path) -> Path:
    p = folder / "spacing.css"
    p.write_text(f"body {{ line-height: {LINE_HEIGHT}; }}\n", encoding="utf-8")
    return p


def build_epub(md_path: Path, out_path: Path, title: str, split: int, author: str | None):
    major = pandoc_major_version()
    split = max(1, split)   # 0(한 줄기) = 제목(h1) 하나만 있으므로 1단계에서 나눠도 파일 하나
    split_opt = f"--split-level={split}" if major >= 3 else f"--epub-chapter-level={split}"
    cmd = [
        "pandoc", str(md_path),
        # citations 끔: [@key] 를 해석하려 하지 않게. 수식은 $...$ / $$...$$
        "-f", "markdown+tex_math_dollars+autolink_bare_uris-citations-yaml_metadata_block",
        "-t", "epub3",
        "--math-method=mathml",                 # 수식을 MathML로 (외부 이미지 서비스 안 씀)
        split_opt,
        "--toc", "--toc-depth=3",
        "--css", str(CSS_PATH),
        "--css", str(_spacing_css(md_path.parent)),
        *[f"--epub-embed-font={f}" for f in sorted(FONTS_DIR.glob("*.otf"))],
        "--resource-path", str(md_path.parent),
        "--metadata", f"title={title}",
        "--metadata", "lang=en",
        "-o", str(out_path),
    ]
    if author:
        cmd += ["--metadata", f"author={author}"]
    if major >= 3:
        cmd.append("--epub-title-page=false")   # 제목은 첫 챕터에 크게 표시
    subprocess.run(cmd, check=True, cwd=md_path.parent)
    repair_epub(out_path)


HTML_EXTRA_CSS = """
/* 브라우저용: 기기 다크 모드를 따라감 */
html { background: #fbfaf7; color: #1d1d1f; }
@media (prefers-color-scheme: dark) { html { background: #121212; color: #e3e3e3; } }
body { max-width: 34em; margin: 0 auto; padding: 0 6% 30vh 6%; }
details.toc { margin: 1.5em 0 2em 0; font-size: 0.85em; line-height: 1.5; }
details.toc summary { cursor: pointer; opacity: 0.7; }
details.toc ul { list-style: none; padding-left: 1em; }
details.toc li { margin: 0.35em 0; }
"""


def build_html(md_path: Path, out_path: Path, title: str):
    """그림·글꼴까지 다 들어간 HTML 한 장. 브라우저에서 처음부터 끝까지 끊김 없이 스크롤."""
    css = CSS_PATH.read_text(encoding="utf-8")
    css = css.replace('url("../fonts/', 'url("' + FONTS_DIR.as_posix() + '/')
    css += f"\nbody {{ line-height: {LINE_HEIGHT}; }}\n" + HTML_EXTRA_CSS
    css_path = md_path.parent / "html.css"
    css_path.write_text(css, encoding="utf-8")
    cmd = [
        "pandoc", str(md_path),
        "-f", "markdown+tex_math_dollars+autolink_bare_uris-citations-yaml_metadata_block",
        "-t", "html5", "--standalone", "--embed-resources", "--math-method=mathml",
        "--toc", "--toc-depth=3",
        "--css", str(css_path),
        "--resource-path", str(md_path.parent),
        "--metadata", f"pagetitle={title}", "--metadata", "lang=en",
        "-o", str(out_path),
    ]
    subprocess.run(cmd, check=True, cwd=md_path.parent)
    h = out_path.read_text(encoding="utf-8")
    h = re.sub(r'<nav id="TOC"[^>]*>(.*?)</nav>',
               r'<details class="toc"><summary>목차</summary>\1</details>', h, count=1, flags=re.S)
    # 목차를 논문 제목 아래로 옮김
    m = re.search(r'<details class="toc">.*?</details>', h, flags=re.S)
    if m:
        toc = m.group(0)
        h = h.replace(toc, "", 1)
        h = re.sub(r'(<h1[^>]*class="[^"]*paper-title[^"]*"[^>]*>.*?</h1>)', lambda x: x.group(1) + toc, h,
                   count=1, flags=re.S)
    out_path.write_text(h, encoding="utf-8")


def repair_epub(epub: Path):
    """PDF 변환기가 남긴 짝 안 맞는 HTML 태그 때문에 리더 앱이 페이지를 못 여는 일을 막음.
    각 챕터를 XML로 검사하고, 깨진 곳은 태그를 닫아 고쳐서 다시 묶음."""
    import zipfile
    import xml.dom.minidom
    try:
        from lxml import etree  # type: ignore
    except ImportError:
        etree = None
    with zipfile.ZipFile(epub) as z:
        items = [(i, z.read(i.filename)) for i in z.infolist()]
    fixed = 0
    out_items = []
    for info, data in items:
        if info.filename.endswith(".opf"):
            # 목차 페이지를 읽기 흐름에서 빼서, 본문이 정말 한 덩어리로 이어지게
            new = re.sub(rb'<itemref idref="nav"\s*/>', b'<itemref idref="nav" linear="no" />', data)
            if new != data:
                data, fixed = new, fixed + 1
        elif info.filename.endswith(".xhtml"):
            try:
                xml.dom.minidom.parseString(data)
            except Exception:
                if etree is None:
                    print(f"  ! {info.filename} 에 깨진 태그가 있어요 (pip install lxml 하면 자동 수리)")
                else:
                    root = etree.fromstring(data, etree.XMLParser(recover=True))
                    data = etree.tostring(root, xml_declaration=True, encoding="UTF-8",
                                          doctype="<!DOCTYPE html>")
                    fixed += 1
        out_items.append((info, data))
    if fixed:
        tmp = epub.with_suffix(".tmp")
        with zipfile.ZipFile(tmp, "w") as z:
            for info, data in out_items:   # mimetype은 맨 앞, 압축 없이 (EPUB 규칙)
                ctype = zipfile.ZIP_STORED if info.filename == "mimetype" else zipfile.ZIP_DEFLATED
                z.writestr(info.filename, data, compress_type=ctype)
        tmp.replace(epub)


# ───────────────────────── 실행 ─────────────────────────

def safe_name(s: str) -> str:
    s = re.sub(r"[^\w\s.\-가-힣]", "", s).strip()
    return re.sub(r"\s+", " ", s)[:80] or "paper"


def _marker_exe():
    """PATH에 없어도 (venv를 activate하지 않고 .venv/bin/python으로 실행) 같은 폴더의 marker_single을 찾음"""
    exe = shutil.which("marker_single")
    if exe:
        return exe
    cand = Path(sys.executable).parent / "marker_single"
    return str(cand) if cand.exists() else None


def has_text_layer(pdf: Path, pages: int = 6) -> bool:
    """앞쪽 몇 쪽에 뽑을 수 있는 글자가 충분히 있으면 True (스캔본이 아님)"""
    import pymupdf
    with pymupdf.open(pdf) as doc:
        n = min(pages, len(doc))
        chars = sum(len(doc[i].get_text().strip()) for i in range(n))
    return n > 0 and chars >= 300 * n


def convert(src: Path, out_dir: Path, engine: str, split: int, keep_md: bool, mode: str,
            fmt: str = "both"):
    print(f"▶ {src.name}")
    with tempfile.TemporaryDirectory(prefix="paper2epub_") as td:
        work = Path(td)
        if src.suffix.lower() == ".md":
            md_path = src
        elif engine == "auto":
            if has_text_layer(src):
                from static_extract import extract_static
                md_path = extract_static(src, work)
            elif _marker_exe():
                print("  · 글자 정보가 없는 PDF(스캔본)라서 Marker로 읽습니다")
                md_path = extract_with_marker(src, work, mode)
            else:
                sys.exit(f"{src.name}: 글자 정보가 없는 PDF(스캔본)예요. 이런 파일은 Marker가 필요합니다.\n"
                         "  설치: pip install marker-pdf  (README의 '스캔본 PDF' 참고)")
        elif engine == "marker":
            md_path = extract_with_marker(src, work, mode)
        elif engine == "static":
            from static_extract import extract_static
            md_path = extract_static(src, work)
        else:
            md_path = extract_with_pymupdf(src, work)

        cleaned, title = clean_markdown(md_path.read_text(encoding="utf-8"), src.stem)
        title = title or src.stem
        clean_path = md_path.parent / (md_path.stem + ".clean.md")
        clean_path.write_text(cleaned, encoding="utf-8")

        outs = []
        if fmt in ("epub", "both"):
            out_path = out_dir / (safe_name(src.stem) + ".epub")
            build_epub(clean_path, out_path, title, split, None); outs.append(out_path)
        if fmt in ("html", "both"):
            out_path = out_dir / (safe_name(src.stem) + ".html")
            build_html(clean_path, out_path, title); outs.append(out_path)
        if keep_md:
            shutil.copy(clean_path, out_dir / (safe_name(src.stem) + ".md"))
    n_sec = sum(1 for ln in cleaned.splitlines() if re.match(r"^#{2,3}\s", ln))
    n_link = len(re.findall(r"\]\(#", cleaned))
    for o in outs:
        print(f"  ✓ {o}")
    print(f"    절 {n_sec}개, 내부 링크 {n_link}개, 제목: {title}")


def main():
    global CHUNK_CHARS, LINE_HEIGHT, SPLIT_LEVEL
    ap = argparse.ArgumentParser(description="논문 PDF → 챕터별 EPUB (오프라인)")
    ap.add_argument("inputs", nargs="+", type=Path, help="PDF 파일, 폴더, 또는 .md")
    ap.add_argument("-o", "--out", type=Path, help="EPUB 저장 폴더 (기본: 원본과 같은 폴더)")
    ap.add_argument("--format", choices=["both", "epub", "html"], default="both",
                    help="both: EPUB + HTML 둘 다 (기본), html: 브라우저에서 끊김 없이 스크롤")
    ap.add_argument("--engine", choices=["auto", "static", "marker", "fast"], default="auto",
                    help="auto: 글자 정보가 있으면 static, 스캔본이면 marker (기본). "
                         "static: 모델 없이 글꼴·좌표 규칙으로 해석 (수식·표·그림은 원본을 잘라 넣음), "
                         "marker: AI 모델로 해석 (스캔본용, 느림), fast: PyMuPDF 단순 추출")
    ap.add_argument("--split", type=int, default=0, choices=[0, 1, 2],
                    help="0=챕터 없이 처음부터 끝까지 쭉 (기본), 1=절마다 챕터, 2=소절마다 챕터")
    ap.add_argument("--offline", action="store_true",
                    help="모델 다운로드도 막고 완전 오프라인으로 실행 (첫 실행 이후)")
    ap.add_argument("--quality", choices=["auto", "fast", "balanced"], default="auto",
                    help="Marker 해석 강도. 수식·표가 깨지면 balanced (느림)")
    ap.add_argument("--chunk", type=int, default=CHUNK_CHARS, metavar="글자수",
                    help="긴 문단을 이 길이 안팎의 1~3문장 덩어리로 나눔 (기본 360, 0=나누지 않음)")
    ap.add_argument("--line-height", type=float, default=LINE_HEIGHT,
                    help="줄간격 (기본 1.6)")
    ap.add_argument("--keep-md", action="store_true", help="정리된 Markdown도 함께 저장")
    a = ap.parse_args()

    CHUNK_CHARS, LINE_HEIGHT, SPLIT_LEVEL = a.chunk, a.line_height, a.split
    if a.offline:
        os.environ["HF_HUB_OFFLINE"] = "1"
        os.environ["TRANSFORMERS_OFFLINE"] = "1"

    files: list[Path] = []
    for p in a.inputs:
        p = p.expanduser()
        if p.is_dir():
            files += sorted(p.glob("*.pdf")) + sorted(p.glob("*.PDF"))
        elif p.exists():
            files.append(p)
        else:
            print(f"없는 파일: {p}", file=sys.stderr)
    if not files:
        sys.exit("변환할 PDF가 없어요.")

    for f in files:
        out_dir = (a.out.expanduser() if a.out else f.parent)
        out_dir.mkdir(parents=True, exist_ok=True)
        try:
            convert(f.resolve(), out_dir.resolve(), a.engine, a.split, a.keep_md, a.quality, a.format)
        except subprocess.CalledProcessError as e:
            print(f"  ✗ 실패: {f.name} ({e})", file=sys.stderr)


if __name__ == "__main__":
    main()
