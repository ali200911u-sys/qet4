#!/bin/bash
# vmm/test.sh — اختبارات الوحدة من مجلد معزول
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
WORK="$(mktemp -d /tmp/vmm_test_XXXXX)"
trap "rm -rf $WORK" EXIT
cp -r "$SCRIPT_DIR/src"        "$WORK/"
cp    "$SCRIPT_DIR/Cargo.toml" "$WORK/"
echo "🧪 تشغيل اختبارات qet4_vmm..."
(cd "$WORK" && ~/.cargo/bin/cargo +nightly-2025-03-02 test 2>&1) \
    | grep -E "test .+\.\.\.|test result|FAILED|error\[" | head -25
echo "✅ اكتملت الاختبارات"
