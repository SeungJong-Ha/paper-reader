/* 논문 리더 — 오프라인 PWA
   · 논문은 이 기기의 IndexedDB에만 저장. 네트워크 요청 없음(CSP로도 차단).
   · 논문 PDF를 이 기기 안에서 바로 변환하거나(parser-worker.js), paper2epub.py가 만든 .html을 가져와서
     앱 자체 스타일로 쭉 이어서 보여 줌. */

/** 반드시 있는 화면 요소 (없으면 index.html과 어긋난 것이므로 바로 오류) */
function $<T extends Element = HTMLElement>(s: string, r: ParentNode = document): T {
  const el = r.querySelector<T>(s);
  if (!el) throw new Error("화면 요소를 찾지 못함: " + s);
  return el;
}
const $$ = <T extends Element = HTMLElement>(s: string, r: ParentNode = document): T[] => [...r.querySelectorAll<T>(s)];

/* ───────────── 저장소 ───────────── */

/** 읽던 위치: 본문 최상위 자식 순번 i, 그 블록 안의 비율 f */
interface Pos { i: number; f: number }

interface PaperMeta {
  id: string;
  title: string;
  fileName: string;
  size: number;
  added: number;
  lastRead: number;
  pos: Pos | null;
  progress: number;
}

const DB_NAME = "paper-reader";
let dbp: Promise<IDBDatabase> | null = null;
function db(): Promise<IDBDatabase> {
  dbp ??= new Promise((res, rej) => {
    const rq = indexedDB.open(DB_NAME, 1);
    rq.onupgradeneeded = () => {
      const d = rq.result;
      d.createObjectStore("papers", { keyPath: "id" });   // 목록용 정보
      d.createObjectStore("bodies");                        // 본문 HTML
    };
    rq.onsuccess = () => res(rq.result);
    rq.onerror = () => rej(rq.error ?? new Error("저장소를 열지 못했어요"));
  });
  return dbp;
}
async function tx<T>(stores: string[], mode: IDBTransactionMode, fn: (t: IDBTransaction) => IDBRequest<T> | void): Promise<T | undefined> {
  const d = await db();
  return new Promise((res, rej) => {
    const t = d.transaction(stores, mode);
    const out = fn(t);
    t.oncomplete = () => res(out ? out.result : undefined);
    t.onerror = () => rej(t.error ?? new Error("저장하지 못했어요"));
  });
}
const getAllPapers = async (): Promise<PaperMeta[]> =>
  (await tx<PaperMeta[]>(["papers"], "readonly", t => t.objectStore("papers").getAll())) ?? [];
const getPaper = (id: string) => tx<PaperMeta | undefined>(["papers"], "readonly", t => t.objectStore("papers").get(id));
const getBody = (id: string) => tx<string | undefined>(["bodies"], "readonly", t => t.objectStore("bodies").get(id));
const putPaper = (meta: PaperMeta, body?: string) => tx(["papers", "bodies"], "readwrite", t => {
  t.objectStore("papers").put(meta);
  if (body !== undefined) t.objectStore("bodies").put(body, meta.id);
});
const deletePaper = (id: string) => tx(["papers", "bodies"], "readwrite", t => {
  t.objectStore("papers").delete(id); t.objectStore("bodies").delete(id);
});

type NumSetting = "fontSize" | "lineHeight" | "margin";
interface Settings extends Record<NumSetting, number> { theme: string }
const LIMITS: Record<NumSetting, [number, number]> = { fontSize: [14, 30], lineHeight: [1.2, 2.4], margin: [2, 16] };
const isNumSetting = (k: string | undefined): k is NumSetting => k === "fontSize" || k === "lineHeight" || k === "margin";

const settings: Settings = (() => {
  const def: Settings = { fontSize: 19, lineHeight: 1.6, margin: 7, theme: "system" };
  try {
    const saved: unknown = JSON.parse(localStorage.getItem("settings") ?? "{}");
    if (saved && typeof saved === "object") {
      const s = saved as Record<string, unknown>;
      for (const k of ["fontSize", "lineHeight", "margin"] as const) {
        const v = s[k];
        if (typeof v === "number" && Number.isFinite(v)) def[k] = v;
      }
      if (typeof s["theme"] === "string") def.theme = s["theme"];
    }
  } catch { /* 저장된 설정이 깨졌으면 기본값 */ }
  return def;
})();
function saveSettings() { try { localStorage.setItem("settings", JSON.stringify(settings)); } catch { /* 저장 불가 */ } }
function applySettings() {
  const r = document.documentElement;
  r.dataset["theme"] = settings.theme;
  r.style.setProperty("--font-size", settings.fontSize + "px");
  r.style.setProperty("--line-height", settings.lineHeight.toFixed(1));
  r.style.setProperty("--margin", settings.margin + "vw");
  $("#out-fontSize").textContent = String(settings.fontSize);
  $("#out-lineHeight").textContent = settings.lineHeight.toFixed(1);
  $("#out-margin").textContent = String(settings.margin);
  $$(".themes button").forEach(b => b.classList.toggle("on", b.dataset["theme"] === settings.theme));
  const bg = getComputedStyle(r).getPropertyValue("--bg").trim();
  $('meta[name="theme-color"]').setAttribute("content", bg || "#121212");
}

/* ───────────── 가져오기 ───────────── */

const STRIP = "script,noscript,iframe,frame,object,embed,link,meta,style,base,form,input,button,textarea,select,details.toc,nav#TOC,header#title-block-header";

function sanitize(doc: Document) {
  $$(STRIP, doc).forEach(e => e.remove());
  for (const el of doc.body.querySelectorAll("*")) {
    for (const a of [...el.attributes]) {
      const n = a.name.toLowerCase(), v = a.value.trim().toLowerCase();
      if (n.startsWith("on") || n === "srcset" || n === "formaction") el.removeAttribute(a.name);
      else if ((n === "href" || n === "src" || n === "xlink:href") && v.startsWith("javascript:")) el.removeAttribute(a.name);
      else if (n === "src" && !v.startsWith("data:")) el.removeAttribute(a.name);   // 외부 그림은 불러오지 않음
    }
  }
}

async function importText(text: string, fileName: string) {
  const doc = new DOMParser().parseFromString(text, "text/html");
  sanitize(doc);
  const h1 = doc.querySelector("h1.paper-title") ?? doc.querySelector("h1");
  const title = h1?.textContent?.trim() || doc.title || fileName.replace(/\.html?$/i, "");
  const body = doc.body.innerHTML;
  if (body.trim().length < 50) throw new Error("본문을 찾지 못했어요");
  const existing = (await getAllPapers()).find(p => p.title === title);
  const id = existing ? existing.id : "p" + Date.now().toString(36) + Math.random().toString(36).slice(2, 6);
  await putPaper({
    id, title, fileName, size: text.length,
    added: existing ? existing.added : Date.now(),
    lastRead: existing ? existing.lastRead : 0,
    pos: existing ? existing.pos : null, progress: existing ? existing.progress : 0,
  }, body);
  return { id, title, replaced: !!existing };
}

/* PDF는 이 기기 안에서 바로 변환 (parser-worker.js + Rust WASM). 논문은 기기 밖으로 나가지 않음. */
interface Pending { res: (html: string) => void; rej: (e: Error) => void }
interface Parser { w: Worker; n: number; wait: Map<number, Pending>; wasm: Promise<ArrayBuffer>; sent: boolean }
let parser: Parser | null = null;

function startParser(): Parser {
  const w = new Worker("parser-worker.js");
  const P: Parser = {
    w, n: 0, wait: new Map(), sent: false,
    wasm: fetch("parser/paper_parser.wasm").then(r => {
      if (!r.ok) throw new Error("변환기 파일을 찾지 못했어요");
      return r.arrayBuffer();
    }),
  };
  w.onmessage = (ev: MessageEvent<ParseReply>) => {
    const p = P.wait.get(ev.data.id);
    P.wait.delete(ev.data.id);
    if (p) { if (ev.data.ok) p.res(ev.data.text); else p.rej(new Error(ev.data.text)); }
  };
  w.onerror = () => {
    for (const p of P.wait.values()) p.rej(new Error("변환 중 오류가 났어요"));
    w.terminate(); parser = null;
  };
  return P;
}

async function pdfToHtml(file: File, buf: ArrayBuffer): Promise<string> {
  const P = parser ??= startParser();
  const wasm = await P.wasm;
  return new Promise((res, rej) => {
    const id = ++P.n;
    P.wait.set(id, { res, rej });
    const name = (file.name || "paper.pdf").replace(/\.pdf$/i, "");
    const msg: ParseRequest = { id, wasm: P.sent ? null : wasm, pdf: buf, name };
    P.w.postMessage(msg, [buf]);
    P.sent = true;
  });
}

async function isPdf(f: File) {
  if (/\.pdf$/i.test(f.name || "") || f.type === "application/pdf") return true;
  const head = new Uint8Array(await f.slice(0, 5).arrayBuffer());
  return String.fromCharCode(...head) === "%PDF-";
}

const errText = (e: unknown) => e instanceof Error ? e.message : String(e);

async function importFiles(files: File[]) {
  let n = 0;
  for (const f of files) {
    try {
      if (await isPdf(f)) {
        busy(`변환 중… ${f.name || "PDF"}`);
        const html = await pdfToHtml(f, await f.arrayBuffer());
        await importText(html, (f.name || "paper.pdf").replace(/\.pdf$/i, ".html"));
      } else {
        await importText(await f.text(), f.name || "paper.html");
      }
      n++;
    }
    catch (e) { toast(`${f.name}: ${errText(e)}`); }
  }
  if (n) {
    toast(`${n}편 가져옴`);
    try { void navigator.storage?.persist?.(); } catch { /* 지원 안 함 */ }
  }
  await renderLibrary();
}

// 안드로이드 공유 메뉴 → 서비스 워커가 받아 둔 파일 처리
async function importSharedInbox() {
  if (!("caches" in window)) return;
  const c = await caches.open("share-inbox");
  const keys = await c.keys();
  const files: File[] = [];
  for (const k of keys) {
    const r = await c.match(k);
    if (!r) continue;
    const name = decodeURIComponent((k.url.split("/").pop() ?? "").replace(/^\d+-/, ""));
    const blob = await r.blob();
    files.push(new File([blob], name, { type: blob.type || "" }));
    await c.delete(k);
  }
  if (files.length) await importFiles(files);
}

/* ───────────── 서재 ───────────── */

function fmtDate(t: number) {
  if (!t) return "안 읽음";
  const d = new Date(t), now = new Date();
  const same = d.toDateString() === now.toDateString();
  return same ? d.toLocaleTimeString("ko-KR", { hour: "2-digit", minute: "2-digit" })
              : d.toLocaleDateString("ko-KR", { month: "short", day: "numeric" });
}

async function renderLibrary() {
  const papers = (await getAllPapers()).sort((a, b) => (b.lastRead || b.added) - (a.lastRead || a.added));
  const ul = $("#paper-list");
  ul.innerHTML = "";
  $("#empty").hidden = papers.length > 0;
  for (const p of papers) {
    const li = document.createElement("li");
    li.className = "paper-item";
    li.innerHTML = `<button class="paper-open"><div class="t"></div>
      <div class="m"><span class="bar"><i></i></span><span class="pct"></span><span class="when"></span></div></button>
      <button class="paper-more" aria-label="더보기">⋯</button>`;
    const pct = Math.round((p.progress || 0) * 100) + "%";
    $(".t", li).textContent = p.title;
    $(".bar i", li).style.width = pct;
    $(".pct", li).textContent = pct;
    $(".when", li).textContent = fmtDate(p.lastRead);
    $(".paper-open", li).onclick = () => { void openPaper(p.id); };
    $(".paper-more", li).onclick = async () => {
      if (confirm(`"${p.title}"\n\n서재에서 지울까요? (이 기기에서만 지워져요)`)) {
        await deletePaper(p.id); await renderLibrary();
      }
    };
    ul.appendChild(li);
  }
}

/* ───────────── 읽기 ───────────── */

const state: {
  id: string | null;
  meta: PaperMeta | null;
  /** 원본 PDF 쪽이 바뀌는 자리 (변환기가 넣은 div.pg) */
  pages: HTMLElement[];
  /** 이 앱이 쌓은 history 항목 수 */
  depth: number;
  /** 링크로 이동하기 전 scrollY들 (뒤로 가기로 돌아올 곳) */
  jumps: number[];
  sheetOpen: boolean;
  saveTimer: number;
  /** 새 버전이 화면을 넘겨받음 → 서재로 돌아갈 때 새로고침 */
  updateReady: boolean;
} = { id: null, meta: null, pages: [], depth: 0, jumps: [], sheetOpen: false, saveTimer: 0, updateReady: false };
const paperEl = $("#paper");

async function openPaper(id: string, pushHistory = true) {
  const [meta, body] = await Promise.all([getPaper(id), getBody(id)]);
  if (!meta || body == null) { toast("논문을 열 수 없어요"); return; }
  state.id = id; state.meta = meta; state.jumps = [];
  paperEl.innerHTML = body;
  for (const a of $$<HTMLAnchorElement>('a[href^="http"]', paperEl)) { a.target = "_blank"; a.rel = "noopener noreferrer"; }
  $("#reader-title").textContent = meta.title;
  state.pages = $$("div.pg[data-p]", paperEl);
  buildToc();
  $("#library").hidden = true;
  $("#reader").hidden = false;
  $("#return-pill").hidden = true;
  if (pushHistory) { history.pushState({ v: "reader" }, ""); state.depth = 1; }
  await waitForImages();
  restorePosition(meta.pos);
  meta.lastRead = Date.now();
  void putPaper(meta);
  onScroll();
}

function waitForImages() {
  const imgs = $$<HTMLImageElement>("img", paperEl).filter(i => !i.complete);
  return Promise.race([
    Promise.all(imgs.map(i => new Promise<void>(r => { i.onload = i.onerror = () => r(); }))),
    new Promise<void>(r => setTimeout(r, 800)),
  ]);
}

function closeReader() {
  savePosition();
  $("#reader").hidden = true;
  $("#library").hidden = false;
  paperEl.innerHTML = "";
  // 서재에서 앱을 나갈 때(화면 숨김) 마지막 논문 위치를 0으로 덮어쓰지 않도록 비움
  state.id = null; state.meta = null; state.pages = []; state.depth = 0; state.jumps = [];
  window.scrollTo(0, 0);
  if (state.updateReady) { location.reload(); return; }
  void renderLibrary();
}

// 읽던 위치: "몇 번째 문단의 몇 % 지점"으로 저장 → 글자 크기를 바꿔도 같은 곳으로 돌아옴
function currentPos(): Pos | null {
  const kids = paperEl.children, top = 70;
  let lo = 0, hi = kids.length - 1, idx = 0;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    const k = kids[mid];
    if (k && k.getBoundingClientRect().bottom < top) lo = mid + 1; else { idx = mid; hi = mid - 1; }
  }
  const el = kids[idx];
  if (!el) return null;
  const r = el.getBoundingClientRect();
  return { i: idx, f: r.height ? Math.max(0, (top - r.top) / r.height) : 0 };
}
function restorePosition(pos: Pos | null) {
  if (!pos) { window.scrollTo(0, 0); return; }
  const el = paperEl.children[pos.i];
  if (!el) return;
  const r = el.getBoundingClientRect();
  window.scrollTo(0, window.scrollY + r.top + r.height * pos.f - 70);
}
function progress() {
  const max = document.documentElement.scrollHeight - innerHeight;
  return max > 0 ? Math.min(1, Math.max(0, scrollY / max)) : 0;
}
function savePosition() {
  if (!state.meta || $("#reader").hidden) return;
  state.meta.pos = currentPos();
  state.meta.progress = progress();
  state.meta.lastRead = Date.now();
  void putPaper(state.meta);
}

// 원본 PDF 쪽 번호: 변환기가 쪽이 바뀌는 자리에 넣은 <div class="pg" data-p data-n> 중 화면 위쪽을 지난 마지막 것
function showPage() {
  const el = $("#page-badge"), pg = state.pages;
  const first = pg[0];
  if (!first) { el.hidden = true; return; }
  const line = innerHeight * 0.3;
  let lo = 0, hi = pg.length - 1, k = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    const m = pg[mid];
    if (m && m.getBoundingClientRect().top < line) { k = mid; lo = mid + 1; } else hi = mid - 1;
  }
  const cur = pg[k];
  const p = cur ? Number(cur.dataset["p"]) : Number(first.dataset["p"]) - 1;
  const n = first.dataset["n"];
  el.textContent = n ? `${p} / ${n}쪽` : `${p}쪽`;
  el.hidden = false;
}

let lastY = 0;
function onScroll() {
  if ($("#reader").hidden) return;
  $("#progress-bar").style.width = (progress() * 100).toFixed(1) + "%";
  showPage();
  const y = scrollY, bar = $("#topbar");
  if (y > lastY + 8 && y > 80) bar.classList.add("hide");
  else if (y < lastY - 8 || y < 80) bar.classList.remove("hide");
  lastY = y;
  clearTimeout(state.saveTimer);
  state.saveTimer = setTimeout(savePosition, 600);
}
addEventListener("scroll", onScroll, { passive: true });
document.addEventListener("visibilitychange", () => { if (document.hidden) savePosition(); });

/* ───── 목차 ───── */
function buildToc() {
  const nav = $("#toc-list");
  nav.innerHTML = "";
  for (const h of $$("h1, h2, h3", paperEl)) {
    if (!h.id) h.id = "h-" + Math.random().toString(36).slice(2, 8);
    const a = document.createElement("a");
    a.href = "#" + h.id;
    a.textContent = (h.textContent ?? "").trim();
    a.className = "l" + h.tagName.slice(1);
    a.onclick = e => {
      e.preventDefault();
      closePanels();
      jumpTo(h, false);
    };
    nav.appendChild(a);
  }
}
function markCurrentToc() {
  const hs = $$("h1, h2, h3", paperEl);
  let cur = hs[0];
  for (const h of hs) { if (h.getBoundingClientRect().top < 120) cur = h; else break; }
  $$("#toc-list a").forEach(a => a.classList.toggle("current", !!cur && a.getAttribute("href") === "#" + cur.id));
  document.querySelector("#toc-list a.current")?.scrollIntoView({ block: "center" });
}

/* ───── 링크: 인용·그림은 미리보기, 절은 이동 ───── */
function targetOf(a: Element) {
  const href = a.getAttribute("href") ?? "";
  if (!href.startsWith("#")) return null;
  let id = href.slice(1);
  try { id = decodeURIComponent(id); } catch { /* 그대로 */ }
  return document.getElementById(id);
}
function blockOf(el: Element): Element {
  return el.closest("p, li, figure, table, h1, h2, h3, h4, div.authors, pre") ?? el;
}
function isCaption(el: Element | null) {
  return !!el && /^(table|figure|fig\.|algorithm)\s*[a-z]?\d/i.test((el.textContent ?? "").trim());
}
function previewNodes(t: Element): Element[] | null {
  const id = t.id || "";
  const b = blockOf(t);
  if (/^(ref-|fn)/.test(id)) return [b];
  if (/^(fig-|tab-|alg-)/.test(id)) {
    const out = [b];
    // 쪽 표시(div.pg)는 건너뛰고 이웃 찾기
    const sib = (n: Element | null, d: "nextElementSibling" | "previousElementSibling") => {
      do { n = n ? n[d] : null; } while (n && n.matches("div.pg"));
      return n;
    };
    const next = sib(b, "nextElementSibling"), prev = sib(b, "previousElementSibling");
    const hasMedia = (n: Element | null): n is Element => !!n && (n.matches("table, figure, pre") || !!n.querySelector("img, table, math"));
    if (isCaption(b)) {                      // 캡션이면 붙어 있는 표·그림도 같이
      if (hasMedia(next)) out.push(next);
      else if (hasMedia(prev)) out.unshift(prev);
    } else if (next && isCaption(next)) out.push(next);
    return out;
  }
  return null;
}

paperEl.addEventListener("click", e => {
  const a = e.target instanceof Element ? e.target.closest("a") : null;
  if (!a) {
    // 링크가 아닌 곳을 톡 치면 위쪽 메뉴를 보이거나 숨김 (글자 선택 중일 땐 무시)
    if (!String(getSelection() ?? "")) $("#topbar").classList.toggle("hide");
    return;
  }
  const t = targetOf(a);
  if (!t) return;                // 외부 링크는 브라우저가 새 탭으로
  e.preventDefault();
  const nodes = previewNodes(t);
  if (nodes) openSheet(nodes, t);
  else jumpTo(t, true);
});

function jumpTo(t: Element, remember: boolean) {
  if (remember) {
    state.jumps.push(scrollY);
    history.pushState({ v: "jump" }, "");
    state.depth++;
    $("#return-pill").hidden = false;
  }
  const b = blockOf(t);
  const y = b.getBoundingClientRect().top + scrollY - 72;
  window.scrollTo({ top: Math.max(0, y), behavior: "auto" });
  b.classList.remove("flash"); void (b as HTMLElement).offsetWidth; b.classList.add("flash");
}
function returnFromJump() {
  const y = state.jumps.pop();
  if (y != null) window.scrollTo(0, y);
  $("#return-pill").hidden = state.jumps.length === 0;
}
$("#return-pill").onclick = () => history.back();

/* ───── 미리보기 시트 ───── */
let sheetTarget: Element | null = null;
function openSheet(nodes: Element[], target: Element) {
  const body = $("#sheet-body");
  body.innerHTML = "";
  for (const n of nodes) {
    const c = n.cloneNode(true);
    if (!(c instanceof Element)) continue;
    c.removeAttribute("id");
    $$("[id]", c).forEach(x => x.removeAttribute("id"));
    $$("a.footnote-back", c).forEach(x => x.remove());
    body.appendChild(c);
  }
  sheetTarget = target;
  $("#sheet").hidden = $("#sheet-overlay").hidden = false;
  body.scrollTop = 0;
  history.pushState({ v: "sheet" }, "");
  state.depth++;
  state.sheetOpen = true;
}
function hideSheet() {
  $("#sheet").hidden = $("#sheet-overlay").hidden = true;
  state.sheetOpen = false;
}
$("#sheet-close").onclick = () => history.back();
$("#sheet-overlay").onclick = () => history.back();
$("#sheet-go").onclick = () => {
  // 시트 상태를 '이동' 상태로 바꿔서, 뒤로 가기 한 번이면 읽던 곳으로 돌아오게
  hideSheet();
  history.replaceState({ v: "jump" }, "");
  state.jumps.push(scrollY);
  $("#return-pill").hidden = false;
  if (sheetTarget) jumpTo(sheetTarget, false);
};

/* ───── 뒤로 가기(안드로이드 뒤로 버튼 포함) ───── */
addEventListener("popstate", () => {
  if (state.depth > 0) state.depth--;
  if (state.sheetOpen) { hideSheet(); return; }
  if (!$("#toc-panel").hidden || !$("#settings-panel").hidden) { closePanels(); return; }
  if (state.jumps.length) { returnFromJump(); return; }
  if (!$("#reader").hidden) closeReader();
});
$("#btn-back").onclick = () => {
  if (state.depth > 0) {
    const n = state.depth;
    state.jumps = []; hideSheet(); closePanels();
    state.depth = 1;
    history.go(-n);     // popstate 한 번 → closeReader
  } else closeReader();
};

/* ───── 패널 ───── */
function openPanel(sel: string) {
  closePanels();
  $(sel).hidden = false;
  $("#sheet-overlay").hidden = false;
  if (sel === "#toc-panel") markCurrentToc();
}
function closePanels() {
  $("#toc-panel").hidden = $("#settings-panel").hidden = true;
  if (!state.sheetOpen) $("#sheet-overlay").hidden = true;
}
$("#btn-toc").onclick = () => openPanel("#toc-panel");
$("#btn-settings").onclick = () => openPanel("#settings-panel");
$("#btn-settings-lib").onclick = () => openPanel("#settings-panel");
$$("[data-close]").forEach(b => b.onclick = closePanels);
$("#sheet-overlay").addEventListener("click", () => { if (!state.sheetOpen) closePanels(); });

$$("[data-set]").forEach(b => b.onclick = () => {
  const k = b.dataset["set"], d = parseFloat(b.dataset["delta"] ?? "0");
  if (!isNumSetting(k)) return;
  const [lo, hi] = LIMITS[k];
  const pos = state.id ? currentPos() : null;
  settings[k] = Math.round(Math.min(hi, Math.max(lo, settings[k] + d)) * 10) / 10;
  saveSettings(); applySettings();
  if (pos) requestAnimationFrame(() => restorePosition(pos));
});
$$("[data-theme]").forEach(b => b.onclick = () => { settings.theme = b.dataset["theme"] ?? "system"; saveSettings(); applySettings(); });
matchMedia("(prefers-color-scheme: light)").addEventListener("change", applySettings);

/* ───── 기타 ───── */
let toastTimer = 0;
function toast(msg: string) {
  const t = $("#toast");
  t.textContent = msg; t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { t.hidden = true; }, 2600);
}
// 오래 걸리는 일: 다음 toast가 나올 때까지 계속 보임
function busy(msg: string) {
  const t = $("#toast");
  t.textContent = msg; t.hidden = false;
  clearTimeout(toastTimer);
}

const fileInput = $<HTMLInputElement>("#file-input");
fileInput.addEventListener("change", () => {
  const files = [...(fileInput.files ?? [])];
  fileInput.value = "";
  void importFiles(files);
});

/* ───── 시작 ───── */
void (async function start() {
  applySettings();
  if ("serviceWorker" in navigator) {
    try {
      // 새 버전이 설치돼 이 화면을 넘겨받으면: 서재 화면이면 바로 새로고침, 읽는 중이면 서재로 돌아갈 때 새로고침
      const hadSW = !!navigator.serviceWorker.controller;
      navigator.serviceWorker.addEventListener("controllerchange", () => {
        if (!hadSW || state.updateReady) return;
        state.updateReady = true;
        const t = $("#toast");
        const converting = !t.hidden && (t.textContent ?? "").startsWith("변환 중");
        if (converting) return;                       // 변환이 끝난 뒤 서재로 돌아갈 때 적용
        if (!$("#library").hidden) location.reload();
        else toast("새 버전을 받았어요. 서재로 돌아가면 적용돼요");
      });
      await navigator.serviceWorker.register("sw.js", { updateViaCache: "none" });
      // 오프라인에서도 PDF를 변환할 수 있게 변환기를 미리 받아 둠 (설치와 별개, 실패해도 괜찮음)
      navigator.serviceWorker.ready.then(r => r.active?.postMessage("prefetch")).catch(() => {});
    } catch { /* 서비스 워커 없이도 앱은 동작 */ }
  }
  const params = new URLSearchParams(location.search);
  if (params.has("shared")) {
    history.replaceState(null, "", location.pathname);
    await importSharedInbox();
  }
  await renderLibrary();
})();
