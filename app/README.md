# 논문 리더 (오프라인 PWA)

논문 PDF를 웹소설처럼 쭉 스크롤해서 읽는 전용 앱입니다. PDF를 넣으면 **폰 안에서 바로** 읽기용으로 변환해요 (Mac이 필요 없어요). Mac의 Python 변환기(`paper2epub.py`, 저장소에는 없음)로 만든 `.html`도 넣을 수 있어요.

- **끊김 없는 스크롤**: 챕터 로딩이 없어요. 위로 살짝 올리거나 본문을 톡 치면 메뉴가 나와요.
- **인용·그림 미리보기**: `(Wang et al., 2024c)`, `Table 2` 같은 링크를 누르면 아래에서 내용이 올라와요. "본문에서 보기"를 누르면 그 위치로 가고, **↩ 읽던 곳으로** 버튼이나 폰의 뒤로 가기로 돌아와요.
- **목차(☰)**, **읽던 위치 기억**, 서재에서 진행률 표시
- **보기 설정(Aa)**: 글자 크기, 줄간격, 좌우 여백, 테마(기기/어둡게/밝게/세피아)
- **정보 유출 없음**: 논문은 폰 안(IndexedDB)에만 저장돼요. 앱은 인터넷으로 아무것도 보내지 않고, 보안 정책(CSP)으로 외부 연결 자체를 막아 둡니다. PDF 변환도 폰 안에서 하고, 변환을 맡은 일꾼(Worker)은 시작하자마자 통신 기능을 지운 채로 돌아요. 설치 후에는 비행기 모드에서도 돌아가요.

## 1. 앱 올리기 (처음 한 번, 약 5분)

PWA로 설치하려면 앱 파일이 HTTPS 주소에 있어야 해요. 가장 쉬운 방법은 **GitHub Pages**(무료)예요.
**올라가는 건 앱 코드뿐이고, 논문은 절대 올라가지 않아요.**

**방법 A: 프로젝트 전체(`paper-reader/`)를 저장소로 올리는 경우 (추천)**

1. github.com에서 **Public** 저장소 `paper-reader`를 만들고, `paper-reader/` 폴더를 그대로 push
   (`.gitignore`가 PDF·EPUB·변환된 HTML은 빼 줘요)
2. 저장소 **Settings → Pages** → Source: **GitHub Actions**
3. push하면 `.github/workflows/github-pages.yml`이 `cargo xtask build`로 변환기(Rust → WASM)와 앱 코드(TypeScript)를 빌드해 `app/` 폴더만 배포해요. 1~2분 뒤 `https://<내 아이디>.github.io/paper-reader/`

**방법 B: 앱 파일만 올리는 경우**

0. 먼저 Mac에서 빌드해요: 저장소 맨 위에서 `cargo xtask build` (Rust·Node.js 필요, `app/`에 `app.js`·`sw.js`·`parser-worker.js`·`parser/paper_parser.wasm`이 생김)
1. **Public** 저장소를 만들고 **uploading an existing file** → 이 `app/` 폴더 *안의* 파일·폴더를 전부 끌어다 놓기
   (`index.html`이 저장소 맨 위에 있어야 해요)
2. **Settings → Pages** → Source: **Deploy from a branch**, Branch: **main / (root)** → Save

> 다른 방법: Cloudflare Pages, Netlify에 폴더를 끌어다 놓아도 돼요. Tailscale을 쓰신다면 Mac mini에서
> `tailscale serve`로 직접 HTTPS로 띄울 수도 있어요 (이러면 앱 코드도 외부에 올라가지 않음).

## 2. 갤럭시에 설치

1. 폰의 **Chrome**에서 위 주소 열기
2. 메뉴(⋮) → **앱 설치** 또는 **홈 화면에 추가** → 설치
3. 홈 화면의 **논문 리더** 아이콘으로 실행

## 3. 논문 넣기

- 앱에서 **＋ 가져오기** → 논문 **PDF** 선택, 또는
- `내 파일`이나 브라우저에서 받은 PDF를 길게 눌러 **공유 → 논문 리더** (앱을 설치해야 공유 목록에 나와요)

PDF는 폰 안에서 변환돼요 (논문 한 편에 몇 초). 변환기는 인터넷을 쓰지 않아요.
종이를 스캔한 PDF(글자 정보가 없는 파일)는 폰에서 변환할 수 없어요. Mac의 Python 변환기(Marker OCR)로 변환한 `.html`을 같은 방법으로 넣으세요.

같은 제목의 논문을 다시 가져오면 내용만 바꾸고 읽던 위치는 그대로 둬요.
지우려면 서재에서 논문 오른쪽 **⋯**를 누르세요.

## 업데이트할 때

`web/src/sw.ts` 맨 위의 `VERSION` 값(예: `paper-reader-v3` → `v4`)을 바꿔서 올려 주세요. 폰에서 앱을 열면 새 버전을 받아 두고, 서재 화면이면 바로 한 번 새로고침돼요 (읽는 중이면 서재로 돌아갈 때).

## 파일 구성

| 파일 | 역할 |
|---|---|
| `index.html`, `app.css`, `app.js` | 앱 화면과 기능 (`app.js`는 `../web/src/app.ts`를 빌드한 것) |
| `sw.js` | 오프라인 실행, 공유 메뉴로 받은 파일 처리 (`../web/src/sw.ts`) |
| `parser-worker.js`, `parser/paper_parser.wasm` | PDF 변환기 (`../web/src/parser-worker.ts` + `../parser/`의 Rust로 만든 WASM) |
| `manifest.webmanifest`, `icons/` | 앱 설치 정보, 아이콘 |
| `fonts/` | Latin Modern 글꼴 (GUST Font License, 자유 배포 가능) |

`app.js`, `sw.js`, `parser-worker.js`, `parser/paper_parser.wasm`은 빌드 결과라 저장소에 넣지 않아요.
고칠 때는 `web/src/`(TypeScript)나 `parser/`(Rust)를 고치고 저장소 맨 위에서 `cargo xtask build`로 만들어요
(가장 엄격한 타입 검사를 통과해야 만들어져요).
