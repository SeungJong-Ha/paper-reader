//! 논문 PDF → 앱용 HTML. converter/static_extract.py + paper2epub.py(clean_markdown, add_links, pandoc HTML)의 Rust 이식.
//! 네트워크를 쓰는 코드는 없다 (WASM으로 폰 브라우저 안에서 돈다).
pub mod pdfread;
pub mod words;
mod stdwidths;
pub mod extract;
pub mod clean;
pub mod html;

use std::collections::HashMap;

/// 정적 해석 결과: Markdown과 그 안에서 `img/이름`으로 가리키는 그림들
pub struct Extracted {
    pub md: String,
    pub images: HashMap<String, Vec<u8>>,
}

/// PDF 바이트 → 앱이 가져오는 HTML 문서 한 장 (그림은 data: URI)
pub fn convert(pdf: &[u8], fallback_title: &str) -> Result<String, String> {
    if !extract::has_text_layer(pdf) {
        return Err("글자 정보가 없는 PDF(스캔본)예요. 이런 파일은 Mac에서 Marker로 변환해 주세요.".into());
    }
    let ex = extract::extract_static(pdf)?;
    let (md, title) = clean::clean_markdown(&ex.md, fallback_title);
    let title = title.unwrap_or_else(|| fallback_title.to_string());
    Ok(html::render_html(&md, &title, &ex.images))
}

// ───────────────────────── WASM 접점 (wasm-bindgen 없이) ─────────────────────────
// JS: p = alloc(n) → 메모리에 PDF·이름 복사 → convert_pdf(...) → out_ptr()/out_len()으로 결과 읽기

static mut OUT: Vec<u8> = Vec::new();

#[unsafe(no_mangle)]
pub extern "C" fn alloc(n: usize) -> *mut u8 {
    let mut v = Vec::<u8>::with_capacity(n.max(1));
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

#[unsafe(no_mangle)]
pub extern "C" fn out_ptr() -> *const u8 { unsafe { (*std::ptr::addr_of!(OUT)).as_ptr() } }

#[unsafe(no_mangle)]
pub extern "C" fn out_len() -> usize { unsafe { (*std::ptr::addr_of!(OUT)).len() } }

/// 반환: 0 = 성공(OUT에 HTML), 1 = 실패(OUT에 한국어 오류 문구). 넘겨준 두 버퍼는 여기서 해제한다.
#[unsafe(no_mangle)]
pub extern "C" fn convert_pdf(pdf: *mut u8, pdf_len: usize, name: *mut u8, name_len: usize) -> u32 {
    let data = unsafe { Vec::from_raw_parts(pdf, pdf_len, pdf_len.max(1)) };
    let name = unsafe { Vec::from_raw_parts(name, name_len, name_len.max(1)) };
    let name = String::from_utf8_lossy(&name).into_owned();
    let (code, out) = match convert(&data, &name) {
        Ok(h) => (0, h.into_bytes()),
        Err(e) => (1, e.into_bytes()),
    };
    unsafe { OUT = out; }
    code
}
