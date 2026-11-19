#!/bin/bash
# console/kani.sh — 5 إثباتات Kani الرياضية الرسمية
set -uo pipefail

WORK="$(mktemp -d /tmp/console_kani_XXXXX)"
trap "rm -rf $WORK" EXIT

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
cp -r "$SCRIPT_DIR/src"        "$WORK/"
cp    "$SCRIPT_DIR/Cargo.toml" "$WORK/"

HARNESSES=(
    "font::proofs::proof_font_magic_validation"
    "font::proofs::proof_glyph_bounds_safety"
    "draw::proofs::proof_pixel_bounds_safety"
    "terminal::proofs::proof_cursor_position_invariant"
    "terminal::proofs::proof_scroll_bounds_safety"
)

echo "🔬 تشغيل إثباتات Kani الرسمية لـ qet4_console..."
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
[[ $FAIL -gt 0 ]] && echo "⚠️  $FAIL إثبات فشل" && exit 1
echo "🏆 جميع الإثباتات الرياضية الرسمية اجتازت بنجاح!"

