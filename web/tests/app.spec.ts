/* 앱 E2E 테스트: 논문 하나를 가져와서 읽기 화면의 주요 기능을 차례로 확인.
   cargo xtask test <논문.pdf 또는 변환된 논문.html>
   (PDF면 앱 안에서 WASM으로 변환하는 경로까지 확인. 논문에 해당 링크가 없으면 그 단계는 건너뜀)
   배포된 사이트 확인: APP_URL=https://…/paper-reader/ cargo xtask test 논문.pdf */

import { test, expect, type Page } from "@playwright/test";

interface Pos { i: number; f: number }

const SAMPLE = process.env["SAMPLE"];

const scrollY = (pg: Page) => pg.evaluate(() => window.scrollY);
// app.js는 일반 스크립트라 최상위 함수 currentPos()가 전역에 있음
const pos = (pg: Page) => pg.evaluate(() =>
  (globalThis as unknown as { currentPos(): Pos | null }).currentPos());

/** 같은 문장 근처인지 (블록 순번이 같고 블록 안 비율 차이가 작음) */
function samePlace(a: Pos | null, b: Pos | null): void {
  expect(a).not.toBeNull();
  expect(b?.i).toBe(a?.i);
  expect(Math.abs((b?.f ?? 0) - (a?.f ?? 0))).toBeLessThan(0.05);
}

test("논문 가져와서 읽기", async ({ page: pg, context, baseURL }, info) => {
  test.skip(!SAMPLE, "SAMPLE(논문 파일 경로)이 없음");
  const origin = new URL(baseURL ?? "").origin;
  const errors: string[] = [];
  const external: string[] = [];
  pg.on("console", m => { if (m.type() === "error") errors.push(m.text()); });
  pg.on("pageerror", e => { errors.push(String(e)); });
  pg.on("request", r => {
    const u = r.url();
    if (!u.startsWith(origin + "/") && !u.startsWith("data:") && !u.startsWith("blob:")) external.push(u);
  });
  const shot = async (name: string) => { await pg.screenshot({ path: info.outputPath(`${name}.png`) }); };

  await test.step("가져오기", async () => {
    await pg.goto("./");
    await shot("0_empty");
    await pg.setInputFiles("#file-input", SAMPLE ?? "");
    await expect(pg.locator(".paper-item").first()).toBeVisible({ timeout: 180_000 });
    await shot("1_library");
    await pg.click(".paper-open");
    await expect(pg.locator("#reader")).toBeVisible();
    await pg.waitForTimeout(1000);
    await shot("2_open");
  });

  const cites = pg.locator('#paper a[href^="#ref-"]');
  if (await cites.count()) {
    await test.step("인용 → 시트 → 본문에서 보기 → 뒤로", async () => {
      const a = cites.nth(Math.min(3, (await cites.count()) - 1));
      await a.scrollIntoViewIfNeeded();
      await pg.waitForTimeout(300);
      const y0 = await scrollY(pg);
      await a.click();
      await expect(pg.locator("#sheet")).toBeVisible();
      await expect(pg.locator("#sheet-body")).not.toBeEmpty();
      await shot("3_cite_sheet");
      await pg.click("#sheet-go");
      await expect(pg.locator("#return-pill")).toBeVisible();
      expect(await scrollY(pg)).not.toBe(y0);
      await shot("4_jumped");
      await pg.goBack();
      await expect(pg.locator("#return-pill")).toBeHidden();
      await expect(pg.locator("#reader")).toBeVisible();
      await expect.poll(() => scrollY(pg)).toBeCloseTo(y0, -1);
    });
  }

  const tabs = pg.locator('#paper a[href^="#tab-"]');
  if (await tabs.count()) {
    await test.step("표 시트", async () => {
      await tabs.first().scrollIntoViewIfNeeded();
      await tabs.first().click();
      await expect(pg.locator("#sheet")).toBeVisible();
      // 정적 변환기는 표를 그림으로 넣으므로 img도 셈
      expect(await pg.locator("#sheet-body table, #sheet-body img").count()).toBeGreaterThan(0);
      await shot("5_table_sheet");
      await pg.goBack();
      await expect(pg.locator("#sheet")).toBeHidden();
      await expect(pg.locator("#reader")).toBeVisible();
    });
  }

  const secs = pg.locator('#paper a[href^="#sec-"]');
  if (await secs.count()) {
    await test.step("절 이동 → 뒤로", async () => {
      await secs.first().scrollIntoViewIfNeeded();
      const ys = await scrollY(pg);
      await secs.first().click();
      await expect.poll(() => scrollY(pg)).not.toBe(ys);
      await pg.goBack();
      await expect.poll(() => scrollY(pg)).toBeCloseTo(ys, -1);
    });
  }

  await test.step("목차", async () => {
    await pg.evaluate(() => { window.scrollTo(0, window.scrollY - 200); });
    await pg.waitForTimeout(300);
    await pg.click("#btn-toc");
    await expect(pg.locator("#toc-panel")).toBeVisible();
    await shot("6_toc");
    await pg.click("#toc-panel [data-close]");
  });

  await test.step("글자 크기 바꿔도 같은 자리", async () => {
    const before = await pos(pg);
    await pg.click("#btn-settings");
    await pg.click('[data-set="fontSize"][data-delta="1"]');
    await pg.click('[data-set="fontSize"][data-delta="1"]');
    await pg.waitForTimeout(300);
    await shot("7_settings");
    samePlace(before, await pos(pg));
    await pg.click("#settings-panel [data-close]");
  });

  if (await pg.locator("#paper div.pg").count()) {
    await test.step("원본 쪽 번호", async () => {
      await expect(pg.locator("#page-badge")).toBeVisible();
      await expect(pg.locator("#page-badge")).toHaveText(/^\d+ \/ \d+쪽$/);
    });
  }

  let saved: Pos | null = null;
  await test.step("서재로 돌아가기", async () => {
    await pg.waitForTimeout(800);
    saved = await pos(pg);
    await pg.evaluate(() => { document.getElementById("topbar")?.classList.remove("hide"); });
    await pg.click("#btn-back");
    await expect(pg.locator("#library")).toBeVisible();
    await shot("8_library_progress");
  });

  await test.step("오프라인 다시 열기 → 읽던 자리", async () => {
    const controlled = () => pg.evaluate(() => navigator.serviceWorker.controller !== null);
    await expect.poll(controlled).toBe(true);
    await pg.reload();
    await expect.poll(controlled).toBe(true);
    await context.setOffline(true);
    await pg.reload();
    await expect(pg.locator(".paper-item").first()).toBeVisible();
    await pg.click(".paper-open");
    await pg.waitForTimeout(1200);
    samePlace(saved, await pos(pg));
    await shot("9_offline_restored");
    await context.setOffline(false);
  });

  expect(errors, "콘솔 오류").toEqual([]);
  expect(external, "다른 곳으로 나간 요청").toEqual([]);
});
