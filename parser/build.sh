#!/bin/sh
# Rust 변환기를 WASM으로 빌드해서 앱 폴더(app/parser/)에 넣는다.
# 처음 한 번: rustup target add wasm32-unknown-unknown
set -e
cd "$(dirname "$0")"
# 결과물에 이 컴퓨터의 경로(홈 폴더 이름 등)가 남지 않게 바꿔 적음
export RUSTFLAGS="--remap-path-prefix=$HOME/.cargo/registry/src=/cargo --remap-path-prefix=$HOME/.rustup=/rustup --remap-path-prefix=$(pwd)=/parser"
cargo build --release --target wasm32-unknown-unknown --lib
mkdir -p ../app/parser
cp target/wasm32-unknown-unknown/release/paper_parser.wasm ../app/parser/
ls -l ../app/parser/paper_parser.wasm
echo "다 됐어요. 앱에 반영하려면 app/sw.js의 VERSION을 올리세요."
