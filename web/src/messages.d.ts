/* 앱 화면(app.ts) ↔ 변환 Worker(parser-worker.ts) 사이에 주고받는 메시지 */

interface ParseRequest {
  id: number;
  /** 변환기 WASM. 첫 요청에만 보내고 그 뒤로는 null */
  wasm: ArrayBuffer | null;
  pdf: ArrayBuffer;
  /** 제목을 못 찾았을 때 쓸 파일 이름 (확장자 없이) */
  name: string;
}

interface ParseReply {
  id: number;
  ok: boolean;
  /** ok면 변환된 HTML 문서, 아니면 사용자에게 보여 줄 오류 문구 */
  text: string;
}
