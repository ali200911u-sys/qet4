#!/bin/bash
set -euo pipefail
WORK="$(mktemp -d /tmp/irq_test_XXXXX)"
trap "rm -rf $WORK" EXIT
cp -r "$(dirname "$0")/src" "$WORK/"; cp "$(dirname "$0")/Cargo.toml" "$WORK/"
echo "🧪 تشغيل اختبارات qet4_irq..."
(cd "$WORK" && ~/.cargo/bin/cargo +nightly-2025-03-02 test 2>&1) \
    | grep -E "test .+\.\.\.|test result|FAILED|error\[" | head -20
echo "✅ اكتملت"
