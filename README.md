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
| `parser/` | 변환기의 Rust 이식 → WASM (앱이 폰 안에서 PDF를 변환할 때 씀) | `parser/README.md` |
| `tests/` | 앱 E2E 테스트 (Playwright) | 파일 맨 위 주석 |
| `.github/workflows/github-pages.yml` | `app/`만 GitHub Pages로 배포하는 워크플로 | `app/README.md` |

