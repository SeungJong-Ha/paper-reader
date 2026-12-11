# Agent guide

If a local **HANDOFF.md** exists (Korean, not committed), read it first. It covers the goal, architecture, the converter↔app HTML contract, what is verified, and next steps.

Hard rules:
- **No network egress**: never add external API calls, telemetry, CDNs or cloud sync to `converter/` or `app/`. Never enable Marker `--use_llm` or pandoc `--webtex`. Do not relax the CSP in `app/index.html`.
- If you change the HTML produced by `converter/paper2epub.py`, update `app/app.js` and `tests/test_app.py` to match (HANDOFF.md §5).
- `parser/` is the Rust port of the converter that runs in the phone (WASM in `app/parser-worker.js`). The Python converter is the reference: when you change a rule in `static_extract.py` or `paper2epub.py`, port it to `parser/src/` too, rebuild with `parser/build.sh`, and bump `VERSION` in `app/sw.js`. New Rust dependencies must be pure Rust with no networking. Keep the worker's removal of network APIs; WASM runs only inside that worker, so the page CSP needs no `'wasm-unsafe-eval'`.
- When shipping app changes, bump `VERSION` in `app/sw.js`.
- Write user-facing text (UI, READMEs) in Korean.
- Never commit papers or converted outputs (`*.pdf`, `*.epub`, converted `*.html`).
