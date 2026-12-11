# paper2epub: 논문을 웹소설처럼 읽기 (오프라인)

논문 PDF를 **처음부터 끝까지 쭉 스크롤하며 읽는** EPUB으로 바꿔 줍니다. 긴 문단은 1~3문장씩 끊고, 본문의 참조는 모두 누르면 이동하는 링크가 됩니다.

- 목차: 절·소절 바로가기
- `Table 2`, `Figure 1`, `Section 3.2`, `Appendix B` → 해당 표·그림·절로
- `(Wang et al., 2024c)`, `[12]` 같은 인용 → 참고문헌 항목으로
- 본문의 URL → 웹 링크
변환은 Mac mini에서만 이루어지고, 논문 내용이 외부로 나가지 않습니다.

> 이제 폰의 논문 리더 앱(`app/`)이 PDF를 직접 변환할 수 있어요 (같은 규칙을 Rust로 옮긴 `parser/`).
> 이 변환기는 **스캔본 PDF**를 읽거나, **EPUB**이 필요하거나, 결과를 Mac에서 손보고 싶을 때 쓰세요.

```
논문.pdf ──(정적 해석기, Mac mini에서)──▶ Markdown ──(pandoc)──▶ 논문.html / 논문.epub ──▶ 폰
```

## 1. 설치 (Mac mini, 처음 한 번만)

터미널에서:

```bash
# pandoc과 파이썬 3.12 설치 (Homebrew가 없다면 https://brew.sh 먼저)
brew install pandoc python@3.12

# 이 폴더로 이동해서 전용 파이썬 환경 만들기
cd ~/Desktop/projects/paper-reader/converter
python3.12 -m venv .venv
source .venv/bin/activate
pip install pymupdf numpy lxml pymupdf4llm
```

기본 해석기(정적 해석기)는 AI 모델 없이 PDF 안의 글자·글꼴·위치 정보만으로 논문 구조를 복원합니다.
따로 내려받을 것이 없고, 논문 한 편에 1~3초 걸립니다.

**스캔본 PDF도 읽어야 한다면 (선택)**: 글자 정보가 없는 PDF(종이를 스캔한 파일)는 Marker(AI 모델)가 필요합니다.

```bash
pip install marker-pdf     # 파이썬 3.10 이상 필요
```

설치해 두면 스캔본일 때만 자동으로 Marker를 씁니다. 첫 사용 때 모델 파일(수 GB)을 **내려받기만** 하고 업로드는 없습니다.
그 뒤로는 `--offline`을 붙이면 인터넷 연결 없이도 돌아갑니다.

## 2. 변환

```bash
cd ~/Desktop/projects/paper-reader/converter && source .venv/bin/activate

python3 paper2epub.py ~/Downloads/논문.pdf -o ~/Books        # 기본 (스캔본이면 자동으로 Marker)
python3 paper2epub.py ~/Papers -o ~/Books                    # 폴더 안 PDF 전부
python3 paper2epub.py 논문.pdf --engine marker               # Marker로 해석 (느림, 스캔본용)
python3 paper2epub.py 논문.pdf --engine marker --quality balanced  # Marker 수식·표가 깨질 때 (더 느림)
python3 paper2epub.py 논문.pdf --split 1                     # 예전처럼 절마다 챕터로 나누기 (2=소절까지)
python3 paper2epub.py 논문.pdf --offline                     # Marker 모델을 받은 뒤 네트워크 완전 차단
python3 paper2epub.py 논문.pdf --chunk 250                   # 덩어리를 더 짧게 (기본 360자, 0=원래 문단 그대로)
python3 paper2epub.py 논문.pdf --line-height 1.8             # 줄간격 더 넓게 (기본 1.6)
```

## 3. 폰으로 옮겨서 읽기

변환하면 **`.epub`과 `.html` 두 파일**이 나와요 (`--format epub` / `--format html`로 하나만 만들 수도 있어요).

- **`.html` (끊김 없이 쭉 스크롤, 추천)**: 그림·글꼴·수식이 모두 파일 하나에 들어 있어 인터넷 없이 열려요.
  갤럭시는 `내 파일`에서 눌러 **Chrome** 또는 **삼성 인터넷**으로 열면 돼요. 기기 다크 모드를 따라가고, 링크를 누른 뒤엔 브라우저 뒤로 가기로 돌아와요.
- **`.epub` (책 앱용)**: 읽던 위치 기억, 하이라이트 등 책 앱 기능을 쓰고 싶을 때. 단, 앱에 따라 목차 항목마다 로딩이 생길 수 있어요.


| 기기 | 추천 앱 | 옮기는 법 |
|---|---|---|
| iPhone / iPad | **Apple Books** (기본 앱) | Mac mini에서 AirDrop → "Books로 열기" |
| Galaxy S25 | **KOReader** (오픈소스, 오프라인) | LocalSend(오픈소스, 같은 Wi-Fi 안에서만 전송) 또는 USB 케이블 |

> ⚠️ Google Play 북에 EPUB을 "업로드"하면 Google 서버로 올라갑니다. 정보 유출을 막으려면 피하세요.
> iCloud Drive나 Google Drive 동기화 폴더에 EPUB을 저장하는 것도 마찬가지입니다.

리더 앱에서 글자 크기, 다크 모드, 페이지 넘김/스크롤 방식을 바꿀 수 있고, 읽던 위치도 기억됩니다.

**Scholaread 같은 모양으로 보이게 하려면** (EPUB에 LaTeX 논문 글꼴 Latin Modern이 들어 있어요)
- Apple Books: 읽기 화면에서 `가가` 메뉴 → 테마 **어두운 테마**, 글꼴 **원본(Original)**
- KOReader: 하단 메뉴 → 글꼴 탭에서 **내장 글꼴(Embedded fonts) 켜기**, 스타일 탭에서 **내장 스타일(Embedded style) 켜기**, 야간 모드 켜기, 스크롤로 읽으려면 보기 모드를 **연속(Continuous)**으로

## 정보가 새지 않는 이유

- **정적 해석기 (기본)**: 네트워크를 전혀 쓰지 않습니다. 모델도 없습니다.
- **Marker (스캔본)**: 내 컴퓨터에서 도는 모델로 PDF를 해석합니다. 외부 AI를 부르는 `--use_llm` 옵션은 이 스크립트가 절대 켜지 않습니다.
- **pandoc**: 수식을 MathML로 넣습니다. 수식을 그림으로 바꿔 주는 외부 서비스(`--webtex`)는 쓰지 않습니다.
- 사용 통계(telemetry)를 끄는 환경 변수를 기본으로 설정합니다.

## 문제 해결

- **수식·표·코드 그림이 작게 보임** → 기본 해석기는 수식·표·그림을 원본 그대로 잘라 넣어요. 표는 링크를 누르면 나오는 미리보기 시트에서 크게 볼 수 있어요.
- **(Marker) 수식이 이상하게 나옴** → `--engine marker --quality balanced`.
- **링크를 누른 뒤 원래 자리로 돌아가기** → Apple Books는 화면 아래 "○○쪽으로 돌아가기", KOReader는 뒤로 가기 제스처/버튼을 쓰세요.
- **제목이 파일 이름으로 나옴** → PDF에서 제목을 찾지 못한 경우예요. 내용에는 영향이 없어요.
- **변환 결과를 직접 고치고 싶음** → `--keep-md`로 Markdown을 받아 고친 뒤 `python3 paper2epub.py 고친파일.md`로 다시 변환하세요.

## 다음에 붙일 수 있는 것

- 한국어 대역 번역: Ollama로 로컬 번역 모델을 돌려서 문단마다 번역문 끼워 넣기
- 감시 폴더: 특정 폴더에 PDF를 넣으면 자동으로 EPUB 생성
