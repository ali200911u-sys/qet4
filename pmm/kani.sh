#!/usr/bin/env bash
# pmm/kani.sh — تشغيل إثباتات Kani لـ qet4_pmm
# يعمل خارج workspace الجذر لتجنب build-std conflict
set -euo pipefail

PMM_DIR="$(cd "$(dirname "$0")" && pwd)"
WORK_DIR="$(mktemp -d /tmp/pmm_kani_XXXXX)"

echo "🔬 تحضير بيئة Kani المعزولة في $WORK_DIR ..."
cp -r "$PMM_DIR/src"              "$WORK_DIR/"
cp    "$PMM_DIR/Cargo.toml"       "$WORK_DIR/"
cp    "$PMM_DIR/rust-toolchain.toml" "$WORK_DIR/"

HARNESSES=(
    "proofs::proof_free_count_matches_zero_bits"
    "proofs::proof_alloc_returns_aligned_free_frame"
    "proofs::proof_dealloc_only_succeeds_for_used_non_reserved"
    "proofs::proof_reserved_pages_stay_used"
    "proofs::proof_contiguous_alloc_uses_free_frames"
)

PASS=0; FAIL=0

for harness in "${HARNESSES[@]}"; do
    short="${harness##*::}"
    echo -n "  🔬 $short ... "
    if ~/.cargo/bin/cargo +nightly-2025-03-02 kani \
            --harness "$harness" \
            -Z unstable-options \
            --ignore-global-asm \
            --manifest-path "$WORK_DIR/Cargo.toml" \
            2>&1 | grep -q "VERIFICATION:- SUCCESSFUL"; then
        echo "✅ PASS"
        ((PASS++)) || true
    else
        echo "❌ FAIL"
        ((FAIL++)) || true
    fi
done

rm -rf "$WORK_DIR"

echo ""
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
echo "  $PASS ✅ نجح  |  $FAIL ❌ فشل"
[[ $FAIL -eq 0 ]] && echo "🎉 جميع الإثباتات نجحت!" || exit 1
