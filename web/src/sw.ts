/* 서비스 워커: 앱 파일을 저장해 두고 오프라인으로 실행 + 안드로이드 공유 메뉴로 받은 파일 처리.
   논문 내용은 어디로도 보내지 않음. */

const sw = self as unknown as ServiceWorkerGlobalScope;

const VERSION = "paper-reader-v11";
const ASSETS = [
  "./", "./index.html", "./app.css", "./app.js", "./manifest.webmanifest",
  "./parser-worker.js",
  "./icons/icon-192.png", "./icons/icon-512.png", "./icons/maskable-512.png",
  "./fonts/lmroman10-regular.otf", "./fonts/lmroman10-italic.otf",
  "./fonts/lmroman10-bold.otf", "./fonts/lmroman10-bolditalic.otf",
  "./fonts/lmromancaps10-regular.otf",
];

// 변환기(WASM, 약 10MB)는 설치를 붙잡지 않도록 따로 받아 둠.
// 큰 파일을 설치 단계에서 받다가 끊기면 서비스 워커가 설치되지 않아 "앱 설치"가 실패함.
const LATE = ["./parser/paper_parser.wasm"];
async function prefetchLate(): Promise<void> {
  const c = await caches.open(VERSION);
  await Promise.all(LATE.map(async u => {
    try {
      if (!(await c.match(u))) await c.add(new Request(u, { cache: "reload" }));
    } catch { /* 나중에 다시 시도 */ }
  }));
}

sw.addEventListener("message", e => { if (e.data === "prefetch") void prefetchLate(); });

// 설치할 때는 브라우저 HTTP 캐시를 건너뛰고 새로 받음 (옛 파일이 새 버전 캐시에 섞이지 않도록)
sw.addEventListener("install", e => {
  e.waitUntil((async () => {
    const c = await caches.open(VERSION);
    await c.addAll(ASSETS.map(u => new Request(u, { cache: "reload" })));
    await sw.skipWaiting();
  })());
});

sw.addEventListener("activate", e => {
  e.waitUntil((async () => {
    const keys = await caches.keys();
    await Promise.all(keys.filter(k => k !== VERSION && k !== "share-inbox").map(k => caches.delete(k)));
    await sw.clients.claim();
    void prefetchLate();   // 기다리지 않음
  })());
});

sw.addEventListener("fetch", e => {
  const url = new URL(e.request.url);
  if (url.origin !== sw.location.origin) return;           // 다른 곳으로 가는 요청은 관여하지 않음 (앱은 만들지도 않음)

  if (e.request.method === "POST" && url.pathname.endsWith("/share-target")) {
    e.respondWith((async () => {
      const form = await e.request.formData();
      const inbox = await caches.open("share-inbox");
      let i = 0;
      for (const f of form.getAll("file")) {
        if (!(f instanceof File)) continue;
        const key = new URL(`./__inbox/${Date.now() + i++}-${encodeURIComponent(f.name || "paper")}`, sw.registration.scope);
        await inbox.put(key, new Response(f));
      }
      return Response.redirect(new URL("./?shared=1", sw.registration.scope).href, 303);
    })());
    return;
  }

  if (e.request.method !== "GET") return;
  e.respondWith((async () => {
    const cached = await caches.match(e.request, { ignoreSearch: true });
    if (cached) return cached;
    try {
      const res = await fetch(e.request);
      if (res.ok && res.type === "basic") {
        const copy = res.clone();
        void caches.open(VERSION).then(c => c.put(e.request, copy));   // 응답은 기다리지 않고 바로 돌려줌
      }
      return res;
    } catch {
      return (await caches.match("./index.html")) ?? Response.error();
    }
  })());
});
