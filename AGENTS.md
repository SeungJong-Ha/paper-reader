# Agent guide

If a local **HANDOFF.md** exists (Korean, not committed), read it first. It covers the goal, architecture, the converter↔app HTML contract, what is verified, and next steps.

Hard rules:
- **No network egress**: never add external API calls, telemetry, CDNs or cloud sync to `app/`, `web/` or `parser/`. Never enable Marker `--use_llm` or pandoc `--webtex`. Do not relax the CSP in `app/index.html`.
- If you change the HTML produced by `parser/` (`html.rs`, `clean.rs`), update `web/src/app.ts` and `web/tests/app.spec.ts` to match (HANDOFF.md §5).
- `parser/` is the paper converter (Rust → WASM, run in `web/src/parser-worker.ts`). The Python converter it was ported from is no longer in the repo (archived locally, gitignored `/converter/`); `parser/` is now the reference. After changing it, rebuild with `cargo xtask build` and bump `VERSION` in `web/src/sw.ts`. New Rust dependencies must be pure Rust with no networking. Keep the worker's removal of network APIs; WASM runs only inside that worker, so the page CSP needs no `'wasm-unsafe-eval'`.
- App code is TypeScript in `web/src/` (strictest tsconfig, `web/tsconfig.base.json`); `app/app.js`, `app/sw.js`, `app/parser-worker.js` and `app/parser/paper_parser.wasm` are build outputs of `cargo xtask build` (`xtask/`, std-only Rust; also `wasm`, `web`, `check`, `test`), gitignored and built by the Pages workflow with the same command. The wasm step remaps local paths and refuses to copy a wasm that still contains them; keep that check. Never edit them directly, and do not loosen the tsconfig or add `any`/`@ts-ignore` to get past errors. The app ships with zero npm runtime dependencies. Dev dependencies are exactly `typescript`, `@playwright/test` and `@types/node`, pinned; do not add others.
- E2E test: `cargo xtask test <paper.pdf|converted.html>` (Playwright, `web/tests/app.spec.ts`, served by `web/tests/serve.ts` on localhost). It must pass with no console errors and no requests leaving the app's origin; run it after app changes. Test code is held to the same strict tsconfig (`web/tsconfig.test.json`).
- When shipping app changes, bump `VERSION` in `web/src/sw.ts`.
- Write user-facing text (UI, READMEs) in Korean.
- Never commit papers or converted outputs (`*.pdf`, `*.epub`, converted `*.html`).
