# paper-reader

논문 PDF를 Scholaread처럼 "웹소설 읽듯이" 읽기 위한 개인용 도구 모음. 모든 처리는 내 기기 안에서만 이루어진다.

```
논문.pdf ──[폰: app/ 논문 리더가 바로 변환 (parser/, Rust → WASM)]──▶ 읽기
논문.pdf ──[converter/ · Mac mini]──▶ 논문.html (+ .epub) ──[폰으로 전송]──▶ [app/ · 논문 리더 PWA]   (스캔본, EPUB이 필요할 때)
```

| 폴더 | 내용 | 설명서 |
|---|---|---|
| `converter/` | PDF → 읽기용 HTML/EPUB 변환기 (`paper2epub.py`) | `converter/README.md` |
| `app/` | 오프라인 뷰어 PWA (PDF 바로 변환, 서재, 끊김 없는 스크롤, 인용 미리보기) | `app/README.md` |
| `web/` | 앱 코드 TypeScript 소스 → `app/*.js` (가장 엄격한 타입 검사), 앱 E2E 테스트(`web/tests/`, Playwright) | `app/README.md` |
| `parser/` | 변환기의 Rust 이식 → WASM (앱이 폰 안에서 PDF를 변환할 때 씀) | `parser/README.md` |
| `xtask/` | 빌드 도구: `cargo xtask build` 하나로 WASM + 앱 JS를 `app/`에 만듦 | 아래 "빌드" |
| `.github/workflows/github-pages.yml` | `cargo xtask build` 후 `app/`만 GitHub Pages로 배포하는 워크플로 | `app/README.md` |

## 빌드

```bash
rustup target add wasm32-unknown-unknown   # 처음 한 번 (Node.js도 필요)
cargo xtask build    # 변환기 WASM(parser/) + 앱 JS(web/) → app/
cargo xtask check    # 타입 검사만 (Rust + TypeScript)
cargo xtask test 논문.pdf   # 빌드 + 앱 E2E 테스트 (휴대폰 크기 Chrome, 스크린샷은 web/test-results/)
```

`cargo xtask wasm`, `cargo xtask web`으로 한쪽만 빌드할 수도 있다. 빌드 결과(`app/*.js`, `app/parser/paper_parser.wasm`)는
저장소에 넣지 않고, push하면 배포 워크플로가 같은 명령으로 만든다.

