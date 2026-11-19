#!/usr/bin/env bash
# pmm/test.sh — تشغيل unit tests على الـ host
# يتجاوز إعدادات build-std من الجذر
set -euo pipefail

PMM_DIR="$(cd "$(dirname "$0")" && pwd)"
WORK_DIR="$(mktemp -d /tmp/pmm_test_XXXXX)"
trap 'rm -rf "$WORK_DIR"' EXIT

echo "🧪 تشغيل qet4_pmm unit tests في بيئة معزولة..."
cp -r "$PMM_DIR/src"                 "$WORK_DIR/"
cp    "$PMM_DIR/Cargo.toml"          "$WORK_DIR/"
cp    "$PMM_DIR/rust-toolchain.toml" "$WORK_DIR/"

(cd "$WORK_DIR" && ~/.cargo/bin/cargo +nightly-2026-08-01 test "$@")

echo ""
echo "✅ اكتملت جميع اختبارات الوحدة بنجاح!"
