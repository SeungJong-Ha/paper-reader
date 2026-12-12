//! paper-reader 빌드 도구. 저장소 어디에서든 `cargo xtask <명령>`으로 실행한다.
//!
//!   build   변환기 WASM + 앱 TypeScript를 빌드해 app/에 넣음 (배포 워크플로도 이것만 부름)
//!   wasm    parser/ → app/parser/paper_parser.wasm
//!   web     web/src/*.ts → app/app.js, sw.js, parser-worker.js (가장 엄격한 타입 검사 포함)
//!   check   타입 검사만 (Rust + TypeScript, 파일을 만들지 않음)
//!   test    build 후 앱 E2E 테스트 (Playwright, 휴대폰 크기 Chrome): cargo xtask test <논문.pdf|.html>

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const WASM_TARGET: &str = "wasm32-unknown-unknown";
const WASM_NAME: &str = "paper_parser.wasm";

type Result<T = ()> = std::result::Result<T, String>;

fn main() -> ExitCode {
    let cmd = env::args().nth(1).unwrap_or_default();
    let root = root();
    let r = match cmd.as_str() {
        "build" => wasm(&root).and_then(|()| web(&root, false)),
        "wasm" => wasm(&root),
        "web" => web(&root, false),
        "check" => check(&root),
        "test" => match env::args_os().nth(2) {
            Some(sample) => wasm(&root).and_then(|()| web(&root, false)).and_then(|()| e2e(&root, Path::new(&sample))),
            None => Err("테스트할 논문 파일을 주세요: cargo xtask test <논문.pdf 또는 변환된 논문.html>".into()),
        },
        "" | "help" | "-h" | "--help" => {
            help();
            return ExitCode::SUCCESS;
        }
        other => Err(format!("모르는 명령: {other}  (cargo xtask help)")),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: {e}");
            ExitCode::FAILURE
        }
    }
}

fn help() {
    println!(
        "cargo xtask <명령>\n\
         \n  build   변환기 WASM + 앱 JS 빌드 → app/ (배포 전 이것 하나)\
         \n  wasm    변환기만: parser/ → app/parser/{WASM_NAME}\
         \n  web     앱 JS만: web/src/*.ts → app/*.js\
         \n  check   타입 검사만 (Rust + TypeScript)\
         \n  test    build 후 앱 E2E 테스트: cargo xtask test <논문.pdf|.html>\
         \n          (배포된 사이트를 확인하려면 APP_URL=https://…/ 을 함께)\
         \n\n처음 한 번: rustup target add {WASM_TARGET}, Node.js 설치\
         \n앱을 바꿨으면 web/src/sw.ts의 VERSION을 올리세요."
    );
}

/// 저장소 맨 위 폴더 (xtask/의 부모)
fn root() -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    dir.parent().unwrap_or(dir).to_path_buf()
}

fn run(cmd: &mut Command) -> Result {
    let shown = format!("{:?}", cmd.get_program());
    let st = cmd.status().map_err(|e| format!("{shown} 실행 못 함: {e}"))?;
    if st.success() { Ok(()) } else { Err(format!("{shown} 실패 ({st})")) }
}

fn cargo() -> Command {
    Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

fn npm() -> Command {
    Command::new(if cfg!(windows) { "npm.cmd" } else { "npm" })
}

/// 변환기 WASM 빌드 → app/parser/
fn wasm(root: &Path) -> Result {
    println!("== 변환기 WASM 빌드 (parser/)");
    // 결과물에 이 컴퓨터의 경로(홈 폴더 이름 등)가 남지 않게 바꿔 적음.
    // WASM 대상에만 적용해서 xtask 자신이나 p2h 빌드 캐시는 건드리지 않음.
    let home = env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let cargo_home = env::var_os("CARGO_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".cargo"));
    let rustup_home = env::var_os("RUSTUP_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".rustup"));
    let remap = [
        (cargo_home.join("registry").join("src"), "/cargo"),
        (cargo_home.join("git").join("checkouts"), "/cargo-git"),
        (rustup_home, "/rustup"),
        (root.to_path_buf(), "/src"),
    ];
    let flags: Vec<String> = remap
        .iter()
        .map(|(from, to)| format!("--remap-path-prefix={}={to}", from.display()))
        .collect();
    let flags = flags.join("\x1f"); // CARGO_ENCODED_RUSTFLAGS: 경로에 공백이 있어도 안전
    run(cargo()
        .current_dir(root)
        .env_remove("RUSTFLAGS")
        .env("CARGO_ENCODED_RUSTFLAGS", &flags)
        .args(["build", "--release", "--package", "paper-parser", "--lib", "--target", WASM_TARGET]))?;

    let target_dir = env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| root.join("target"));
    let built = target_dir.join(WASM_TARGET).join("release").join(WASM_NAME);
    let bytes = fs::read(&built).map_err(|e| format!("{} 읽기 실패: {e}", built.display()))?;

    // 공개 저장소로 배포되므로 내 컴퓨터 경로가 들어 있으면 멈춤
    let mut leaks: Vec<&OsStr> = vec![root.as_os_str()];
    if !home.as_os_str().is_empty() {
        leaks.push(home.as_os_str());
    }
    for p in leaks {
        let needle = p.as_encoded_bytes();
        if needle.len() > 1 && bytes.windows(needle.len()).any(|w| w == needle) {
            return Err(format!("WASM에 이 컴퓨터의 경로가 남아 있어요 ({}). 복사하지 않았어요.", p.display()));
        }
    }

    let out_dir = root.join("app").join("parser");
    fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let out = out_dir.join(WASM_NAME);
    fs::write(&out, &bytes).map_err(|e| format!("{} 쓰기 실패: {e}", out.display()))?;
    println!("   → app/parser/{WASM_NAME} ({:.1} MB)", bytes.len() as f64 / 1e6);
    Ok(())
}

/// TypeScript 의존성(typescript 하나) 설치: lock 파일 그대로, 설치 스크립트는 실행하지 않음
fn npm_ci(web_dir: &Path) -> Result {
    if web_dir.join("node_modules").join("typescript").is_dir() {
        return Ok(());
    }
    run(npm().current_dir(web_dir).args(["ci", "--ignore-scripts"]))
}

/// 앱 TypeScript → app/*.js
fn web(root: &Path, check_only: bool) -> Result {
    let web_dir = root.join("web");
    println!("== 앱 TypeScript {} (web/)", if check_only { "검사" } else { "빌드" });
    npm_ci(&web_dir)?;
    run(npm().current_dir(&web_dir).args(["run", "--silent", if check_only { "check" } else { "build" }]))?;
    if !check_only {
        println!("   → app/app.js, app/sw.js, app/parser-worker.js");
    }
    Ok(())
}

fn check(root: &Path) -> Result {
    println!("== Rust 검사");
    run(cargo().current_dir(root).args(["check", "--workspace", "--all-targets"]))?;
    run(cargo().current_dir(root).args(["check", "--package", "paper-parser", "--lib", "--target", WASM_TARGET]))?;
    web(root, true)
}

/// 앱 E2E 테스트 (web/tests/app.spec.ts). 스크린샷은 web/test-results/
fn e2e(root: &Path, sample: &Path) -> Result {
    let sample = fs::canonicalize(sample).map_err(|e| format!("{}: {e}", sample.display()))?;
    let web_dir = root.join("web");
    println!("== 앱 E2E 테스트 ({})", sample.file_name().unwrap_or_default().to_string_lossy());
    // 테스트용 Chrome (이미 있으면 그대로)
    run(npm().current_dir(&web_dir).args(["exec", "--", "playwright", "install", "chromium"]))?;
    run(npm().current_dir(&web_dir).env("SAMPLE", &sample).args(["run", "--silent", "test"]))
}
