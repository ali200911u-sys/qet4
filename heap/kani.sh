#!/bin/bash
# heap/kani.sh — تشغيل إثباتات Kani الرياضية
# نسخ الملفات لمجلد /tmp معزول (تجنب build-std conflict من workspace الجذر)
set -uo pipefail   # لا set -e — نتابع حتى لو فشل إثبات

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
WORK="$(mktemp -d /tmp/heap_kani_XXXXX)"
trap "rm -rf $WORK" EXIT

cp -r "$SCRIPT_DIR/src"                "$WORK/"
cp    "$SCRIPT_DIR/Cargo.toml"         "$WORK/"
cp    "$SCRIPT_DIR/rust-toolchain.toml" "$WORK/"   # ← مطلوب: يُعرّف الإصدار لـ Kani

HARNESSES=(
    "proofs::proof_no_overlap"
    "proofs::proof_alignment_maintained"
    "proofs::proof_memory_conservation"
    "proofs::proof_coalescing_complete"
    "proofs::proof_no_padding_leak"
)

echo "🔬 التحقق الرياضي بـ Kani — qet4_heap"
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
PASS=0; FAIL=0

for h in "${HARNESSES[@]}"; do
    short="${h##*::}"
    echo -n "🔬 $short ... "
    # ← nightly-2025-03-02: الإصدار المثبت والمدعوم من Kani
    result=$(cd "$WORK" && ~/.cargo/bin/cargo +nightly-2025-03-02 kani \
        --harness "$h" \
        -Z unstable-options --ignore-global-asm \
        2>&1 || true)
    if echo "$result" | grep -q "VERIFICATION:- SUCCESSFUL"; then
        echo "✅ PASS"
        PASS=$((PASS+1))
    else
        echo "❌ FAIL"
        echo "$result" | grep -E "error|FAILED|assertion|check\[" | head -3
        FAIL=$((FAIL+1))
    fi
done

echo ""
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
echo "النتيجة: ✅ $PASS passed  ❌ $FAIL failed"
[ "$FAIL" -eq 0 ] && echo "🏆 كل الإثباتات اجتازت"
exit $FAIL
