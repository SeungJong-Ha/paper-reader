"""앱 E2E 테스트 (휴대폰 크기 Chrome).
사용법:
  cargo xtask build                            # 변환기 WASM + 앱 JS를 app/에 만들기
  cd app && python3 -m http.server 8765 &      # 앱 띄우기 (localhost라 서비스 워커 동작)
  pip install playwright && playwright install chromium
  python3 tests/test_app.py <논문.pdf 또는 변환된 논문.html> [스크린샷 폴더]
  (PDF면 앱 안에서 WASM으로 변환하는 경로까지 확인)
"""
import sys, os
from playwright.sync_api import sync_playwright
URL = os.environ.get('APP_URL', 'http://localhost:8765/')
SAMPLE = sys.argv[1]
OUT = sys.argv[2] if len(sys.argv) > 2 else '/tmp/paper-reader-shots'
os.makedirs(OUT, exist_ok=True)
shots=[]
def shot(pg,name): p=f'{OUT}/app_{name}.png'; pg.screenshot(path=p); shots.append(p)
with sync_playwright() as p:
    b=p.chromium.launch()
    ctx=b.new_context(viewport={'width':360,'height':780}, device_scale_factor=3, color_scheme='dark', has_touch=True, is_mobile=True)
    pg=ctx.new_page(); errs=[]; ext=[]
    pg.on('console', lambda m: errs.append(m.text) if m.type=='error' else None)
    pg.on('pageerror', lambda e: errs.append(str(e)))
    pg.on('request', lambda r: ext.append(r.url) if not r.url.startswith(('http://localhost:8765','data:','blob:')) else None)
    pg.goto(URL); pg.wait_for_timeout(1000); shot(pg,'0_empty')
    pg.set_input_files('#file-input',SAMPLE)
    pg.wait_for_selector('.paper-item', timeout=180000); pg.wait_for_timeout(500)
    print('library items', pg.locator('.paper-item').count()); shot(pg,'1_library')
    pg.click('.paper-open'); pg.wait_for_timeout(1200); shot(pg,'2_open')
    # citation (논문에 해당 링크가 없으면 그 단계는 건너뜀)
    cites=pg.locator('#paper a[href^="#ref-"]')
    if cites.count():
        a=cites.nth(min(3, cites.count()-1)); a.scroll_into_view_if_needed(); pg.wait_for_timeout(300)
        y0=pg.evaluate('scrollY'); a.click(); pg.wait_for_timeout(400)
        print('sheet visible', pg.is_visible('#sheet'), pg.inner_text('#sheet-body')[:120].replace('\n',' ')); shot(pg,'3_cite_sheet')
        pg.click('#sheet-go'); pg.wait_for_timeout(400); y1=pg.evaluate('scrollY'); print('jumped', y0,'->',y1,'pill', pg.is_visible('#return-pill')); shot(pg,'4_jumped')
        pg.go_back(); pg.wait_for_timeout(400); print('back to', pg.evaluate('scrollY'), 'pill', pg.is_visible('#return-pill'), 'reader still', pg.is_visible('#reader'))
    else:
        print('skip: no citation links')
    # table (정적 변환기는 표를 그림으로 넣으므로 img도 셈)
    tabs=pg.locator('#paper a[href^="#tab-"]')
    if tabs.count():
        t=tabs.first; t.scroll_into_view_if_needed(); t.click(); pg.wait_for_timeout(400)
        print('table sheet', pg.is_visible('#sheet'), pg.locator('#sheet-body table, #sheet-body img').count()); shot(pg,'5_table_sheet')
        pg.go_back(); pg.wait_for_timeout(300); print('sheet closed', not pg.is_visible('#sheet'), 'reader', pg.is_visible('#reader'))
    else:
        print('skip: no table links')
    # section link
    secs=pg.locator('#paper a[href^="#sec-"]')
    if secs.count():
        s=secs.first; s.scroll_into_view_if_needed(); ys=pg.evaluate('scrollY'); s.click(); pg.wait_for_timeout(300)
        print('sec jump', ys,'->',pg.evaluate('scrollY')); pg.go_back(); pg.wait_for_timeout(300); print('sec back', pg.evaluate('scrollY'))
    else:
        print('skip: no section links')
    # toc
    pg.evaluate('scrollTo(0, scrollY-200)'); pg.wait_for_timeout(300)
    pg.click('#btn-toc'); pg.wait_for_timeout(300); shot(pg,'6_toc'); pg.click('#toc-panel [data-close]')
    # settings + position keep
    pos_before=pg.evaluate('JSON.stringify(currentPos())'); pg.click('#btn-settings'); pg.wait_for_timeout(200)
    pg.click('[data-set="fontSize"][data-delta="1"]'); pg.click('[data-set="fontSize"][data-delta="1"]'); pg.wait_for_timeout(300)
    shot(pg,'7_settings'); print('pos before/after font change', pos_before, pg.evaluate('JSON.stringify(currentPos())'))
    pg.click('#settings-panel [data-close]')
    # 원본 PDF 쪽 번호 (변환기가 넣은 div.pg가 있을 때만)
    if pg.locator('#paper div.pg').count():
        print('page badge', pg.is_visible('#page-badge'), pg.inner_text('#page-badge'))
    else:
        print('skip: no page markers')
    # back to library via button, reopen and restore
    pg.wait_for_timeout(800); saved=pg.evaluate('JSON.stringify(currentPos())')
    pg.evaluate("document.getElementById('topbar').classList.remove('hide')"); pg.click('#btn-back'); pg.wait_for_timeout(600); print('library visible', pg.is_visible('#library')); shot(pg,'8_library_progress')
    # offline reload
    print('sw', pg.evaluate('navigator.serviceWorker.controller ? "controlled" : "not yet"'))
    pg.reload(); pg.wait_for_timeout(800); print('sw after reload', pg.evaluate('navigator.serviceWorker.controller ? "controlled" : "no"'))
    ctx.set_offline(True); pg.reload(); pg.wait_for_timeout(1000); print('offline items', pg.locator('.paper-item').count())
    pg.click('.paper-open'); pg.wait_for_timeout(1200); print('restored', saved, pg.evaluate('JSON.stringify(currentPos())')); shot(pg,'9_offline_restored')
    print('errors', errs[:5]); print('external requests', ext[:5])
    b.close()
