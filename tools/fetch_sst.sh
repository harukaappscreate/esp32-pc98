#!/bin/sh
# Copyright (c) 2026 haruka_apps. MIT License.
# SingleStepTests/80386 (MIT) を third_party/80386 に取得する（リポジトリには同梱しない）。
set -e
cd "$(dirname "$0")/.."
mkdir -p third_party
if [ ! -d third_party/80386 ]; then
    git clone --depth 1 https://github.com/SingleStepTests/80386.git third_party/80386
fi
echo "実行例: cargo run --release -p i386 --example sst -- third_party/80386"
