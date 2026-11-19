#!/bin/bash
# arch/kani.sh — تشغيل إثباتات Kani الرياضية الرسمية (5 إثباتات)
set -uo pipefail

WORK="$(mktemp -d /tmp/arch_kani_XXXXX)"
trap "rm -rf $WORK" EXIT

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
cp -r "$SCRIPT_DIR/src"        "$WORK/"
cp    "$SCRIPT_DIR/Cargo.toml" "$WORK/"

HARNESSES=(
    "proof_gdt_bounds"
    "proof_user_kernel_privilege_isolation"
    "proof_sysret_selector_order"
    "proof_idt_bounds_safety"
    "proof_idt_handler_address_determinism"
)

echo "🔬 تشغيل إثباتات Kani الرسمية لـ qet4_arch..."
echo ""

PASS=0
FAIL=0

for h in "${HARNESSES[@]}"; do
    printf "  %-52s " "$h"
    result=$(cd "$WORK" && ~/.cargo/bin/cargo +nightly-2025-03-02 kani \
        --harness "$h" \
        -Z unstable-options \
        --ignore-global-asm \
        --no-unwinding-checks \
        2>&1 || true)

    if echo "$result" | grep -q "VERIFICATION:- SUCCESSFUL"; then
        echo "✅ PASS"
        PASS=$((PASS + 1))
    else
        echo "❌ FAIL"
        echo "$result" | grep -E "error|FAILED|VERIFICATION" | head -5
        FAIL=$((FAIL + 1))
    fi
done

echo ""
echo "─────────────────────────────────────────"
echo "📊 النتيجة: $PASS/${#HARNESSES[@]} إثبات ناجح"

if [[ $FAIL -gt 0 ]]; then
    echo "⚠️  $FAIL إثبات فشل"
    exit 1
fi

echo "🏆 جميع الإثباتات الرياضية الرسمية اجتازت بنجاح!"
