#!/bin/bash
# console/test.sh — تشغيل 13 اختبار وحدة على المضيف
set -euo pipefail

WORK="$(mktemp -d /tmp/console_test_XXXXX)"
trap "rm -rf $WORK" EXIT

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
cp -r "$SCRIPT_DIR/src"        "$WORK/"
cp    "$SCRIPT_DIR/Cargo.toml" "$WORK/"

echo "🧪 تشغيل اختبارات qet4_console على المضيف..."

(cd "$WORK" && ~/.cargo/bin/cargo +nightly-2025-03-02 test) \
    2>&1 | grep -E "test .+\.\.\.|test result|FAILED|error\[" | head -30

echo "✅ اكتملت الاختبارات"

