//! 영어 낱말 사전 (줄 끝 하이픈 처리용). converter는 /usr/share/dict/words(Webster 2판, 공개 저작물)를 읽고,
//! 폰에는 그 파일이 없으므로 같은 목록을 소문자·정렬·zlib 압축해서 넣어 둔다 (data/words.zlib, 약 720KB).
use std::sync::LazyLock;

static RAW: &[u8] = include_bytes!("../data/words.zlib");

struct Dict { bytes: Vec<u8>, starts: Vec<u32> }

static DICT: LazyLock<Dict> = LazyLock::new(|| {
    let bytes = miniz_oxide::inflate::decompress_to_vec_zlib(RAW).unwrap_or_default();
    let mut starts = vec![0u32];
    for (i, &b) in bytes.iter().enumerate() { if b == b'\n' { starts.push(i as u32 + 1) } }
    Dict { bytes, starts }
});

fn word_at(d: &Dict, i: usize) -> &[u8] {
    let s = d.starts[i] as usize;
    let e = d.starts.get(i + 1).map(|&x| x as usize - 1).unwrap_or(d.bytes.len());
    &d.bytes[s..e]
}

/// 소문자 낱말이 사전에 있는지
pub fn contains(w: &str) -> bool {
    let d = &*DICT;
    if d.bytes.is_empty() { return false; }
    let key = w.as_bytes();
    let (mut lo, mut hi) = (0usize, d.starts.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        match word_at(d, mid).cmp(key) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => return true,
        }
    }
    false
}
