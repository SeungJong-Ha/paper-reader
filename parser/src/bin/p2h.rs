//! 맥에서 이식 결과를 Python과 비교하기 위한 명령줄 도구
//!   p2h pdf  <in.pdf> <outdir>   → outdir/<stem>.md, img/*, clean.md, out.html
//!   p2h clean <in.md> <outdir>    → clean.md + out.html (그림은 in.md 옆 img/에서)
use std::{collections::HashMap, fs, path::Path};

fn load_imgs(dir: &Path) -> HashMap<String, Vec<u8>> {
    let mut m = HashMap::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            m.insert(e.file_name().to_string_lossy().into_owned(), fs::read(e.path()).unwrap());
        }
    }
    m
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a[1] == "gfx" {
        let d = paper_parser::pdfread::Doc::open(&fs::read(&a[2]).unwrap()).unwrap();
        let (im, cl) = d.graphics(a[3].parse().unwrap());
        println!("images {:?}", im.iter().map(|r| (r.x0 as i32, r.y0 as i32, r.x1 as i32, r.y1 as i32)).collect::<Vec<_>>());
        println!("clusters {:?}", cl.iter().map(|r| (r.x0 as i32, r.y0 as i32, r.x1 as i32, r.y1 as i32)).collect::<Vec<_>>());
        return;
    }
    if a[1] == "glyphs" {
        let d = paper_parser::pdfread::Doc::open(&fs::read(&a[2]).unwrap()).unwrap();
        for l in d.debug_glyphs(a[3].parse().unwrap()) { println!("{l}") }
        return;
    }
    let (cmd, inp, out) = (a[1].as_str(), Path::new(&a[2]), Path::new(&a[3]));
    fs::create_dir_all(out.join("img")).unwrap();
    let stem = inp.file_stem().unwrap().to_string_lossy().into_owned();
    let (md, imgs) = match cmd {
        "pdf" => {
            let ex = paper_parser::extract::extract_static(&fs::read(inp).unwrap()).expect("extract");
            for (k, v) in &ex.images { fs::write(out.join("img").join(k), v).unwrap(); }
            fs::write(out.join(format!("{stem}.md")), &ex.md).unwrap();
            (ex.md, ex.images)
        }
        "clean" => (fs::read_to_string(inp).unwrap(), load_imgs(&inp.parent().unwrap().join("img"))),
        _ => panic!("pdf | clean"),
    };
    let (cleaned, title) = paper_parser::clean::clean_markdown(&md, &stem);
    fs::write(out.join("clean.md"), &cleaned).unwrap();
    let title = title.unwrap_or(stem);
    fs::write(out.join("title.txt"), &title).unwrap();
    fs::write(out.join("out.html"), paper_parser::html::render_html(&cleaned, &title, &imgs)).unwrap();
}
