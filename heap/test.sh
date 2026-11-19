#!/bin/bash
# heap/test.sh — تشغيل اختبارات الوحدة على الـ host
# يُشغَّل من مجلد مؤقت معزول (كما في pmm/test.sh) لتجنب
# تعارض build-std من workspace الجذر (E0152)
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
WORK="$(mktemp -d /tmp/heap_test_XXXXX)"
trap "rm -rf $WORK" EXIT

cp -r "$SCRIPT_DIR/src"        "$WORK/"
cp    "$SCRIPT_DIR/Cargo.toml" "$WORK/"

echo "🧪 تشغيل اختبارات qet4_heap..."
(cd "$WORK" && ~/.cargo/bin/cargo +nightly-2025-03-02 test 2>&1) \
    | grep -E "test .+\.\.\.|test result|FAILED|error\[" | head -25

echo ""
echo "✅ اكتملت الاختبارات"
