/* 앱 E2E 테스트 설정 (휴대폰 크기 Chrome). 실행: cargo xtask test <논문.pdf 또는 변환된 논문.html> */

import { defineConfig } from "@playwright/test";

const PORT = 8766;

export default defineConfig({
  testDir: "tests",
  testMatch: "*.spec.ts",
  timeout: 300_000,
  workers: 1,
  reporter: "list",
  outputDir: "test-results",
  use: {
    baseURL: process.env["APP_URL"] ?? `http://localhost:${PORT}/`,
    viewport: { width: 360, height: 780 },
    deviceScaleFactor: 3,
    colorScheme: "dark",
    hasTouch: true,
    isMobile: true,
    browserName: "chromium",
  },
  // APP_URL을 주면(배포된 사이트 확인) 로컬 서버를 띄우지 않음
  ...(process.env["APP_URL"] ? {} : {
    webServer: {
      command: `node tests/serve.ts ${PORT}`,
      url: `http://localhost:${PORT}/`,
      reuseExistingServer: false,
    },
  }),
});
