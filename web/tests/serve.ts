/* 테스트용 정적 서버: app/ 폴더만 localhost로 띄움 (서비스 워커는 localhost에서 동작).
   node tests/serve.ts [포트]   (Node 24는 .ts를 바로 실행) */

import { createServer } from "node:http";
import { readFile, stat } from "node:fs/promises";
import { extname, join, normalize, sep } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("../../app/", import.meta.url));
const PORT = Number(process.argv[2] ?? 8766);

const TYPES: Readonly<Record<string, string>> = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json",
  ".webmanifest": "application/manifest+json",
  ".wasm": "application/wasm",
  ".png": "image/png",
  ".svg": "image/svg+xml",
  ".otf": "font/otf",
};

async function resolve(urlPath: string): Promise<string | null> {
  let rel: string;
  try { rel = decodeURIComponent(urlPath); } catch { return null; }
  const file = normalize(join(ROOT, rel));
  if (!file.startsWith(ROOT)) return null;               // app/ 밖은 주지 않음
  try {
    const s = await stat(file);
    if (s.isDirectory()) return resolve(join(rel, "index.html"));
    return s.isFile() ? file : null;
  } catch { return null; }
}

createServer((req, res) => {
  void (async () => {
    if (req.method !== "GET" && req.method !== "HEAD") { res.writeHead(405).end(); return; }
    const path = new URL(req.url ?? "/", "http://localhost").pathname;
    const file = await resolve(path.endsWith("/") ? path + "index.html" : path);
    if (!file) { res.writeHead(404).end(); return; }
    const body = await readFile(file);
    res.writeHead(200, {
      "content-type": TYPES[extname(file)] ?? "application/octet-stream",
      "cache-control": "no-cache",
    });
    res.end(req.method === "HEAD" ? undefined : body);
  })().catch(() => { if (!res.headersSent) res.writeHead(500); res.end(); });
}).listen(PORT, "127.0.0.1", () => {
  console.log(`app/ → http://localhost:${PORT}/  (${ROOT.split(sep).slice(-2).join(sep)})`);
});
