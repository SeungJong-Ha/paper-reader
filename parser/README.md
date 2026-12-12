# parser: 폰에서 바로 하는 논문 변환기 (Rust → WASM)

Python 변환기(`static_extract.py` 정적 해석기, `paper2epub.py`의 정리·링크·HTML 단계)를 Rust로 옮긴 것입니다. Python 변환기는 2026-12-12부터 저장소에서 빼고 보관용으로만 둡니다. 이제 이 crate가 기준입니다.
WASM으로 빌드해서 앱(`web/src/parser-worker.ts`)이 **폰 브라우저 안에서** PDF를 바로 변환합니다. Mac이 필요 없고, 논문이 기기 밖으로 나가지 않습니다.

- 순수 Rust, C 코드 없음. 쓰는 라이브러리: `pdf_oxide`(글자·글꼴·위치), `hayro`(그림·수식 영역 그리기),
  `regex`/`fancy-regex`, `skrifa`, `jpeg-encoder`, `miniz_oxide`. 모두 통신 기능이 없습니다.
- 영어 낱말 사전(줄 끝 하이픈 처리)은 `/usr/share/dict/words`(Webster 2판, 공개 저작물)를 압축해서 `data/words.zlib`로 넣었습니다.

## 빌드

```bash
rustup target add wasm32-unknown-unknown   # 처음 한 번
cargo xtask wasm                           # → app/parser/paper_parser.wasm (앱 JS까지: cargo xtask build)
```

빌드 도구(`../xtask/`)가 WASM 안에 이 컴퓨터의 경로가 남지 않게 바꿔 적고, 그래도 남아 있으면 복사하지 않고 멈춥니다.
WASM은 저장소에 넣지 않고 배포 워크플로가 같은 명령으로 만듭니다. 고친 뒤에는 `web/src/sw.ts`의 `VERSION`을 올려야 폰에 새 변환기가 내려갑니다.

## Mac에서 확인 (Python 결과와 비교)

```bash
cargo build --bin p2h                         # 결과는 저장소 맨 위 target/ (workspace)
../target/debug/p2h pdf 논문.pdf 출력폴더      # 출력폴더/<이름>.md, clean.md, out.html, img/
../target/debug/p2h clean 정적해석.md 출력폴더  # 정리·링크·HTML 단계만
P2H_DEBUG=1 ../target/debug/p2h pdf 논문.pdf 출력폴더   # 덩어리 분류·그림 영역을 stderr로
```

옮길 때의 기록:
- `src/clean.rs`, `src/html.rs`: 공개 논문 56편에서 Python(+pandoc)과 결과가 같았습니다.
- `src/extract.rs`, `src/pdfread.rs`: 같은 규칙이지만 글자를 읽는 라이브러리가 달라(PyMuPDF ↔ pdf_oxide) 결과가 조금 다릅니다.
  56편 합계로 인용 링크·참고문헌·절 링크·끊긴 문단 수는 거의 같습니다.
