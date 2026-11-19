#!/bin/bash
# vmm/kani.sh — إثباتات Kani الرياضية
set -uo pipefail
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
WORK="$(mktemp -d /tmp/vmm_kani_XXXXX)"
trap "rm -rf $WORK" EXIT
cp -r "$SCRIPT_DIR/src"                "$WORK/"
cp    "$SCRIPT_DIR/Cargo.toml"         "$WORK/"
cp    "$SCRIPT_DIR/rust-toolchain.toml" "$WORK/"
HARNESSES=(
    "proofs::proof_offset_preserved"
    "proofs::proof_canonical_roundtrip"
    "proofs::proof_flags_dont_corrupt_addr"
    "proofs::proof_privilege_isolation"
    "proofs::proof_unmap_determinism"
)
echo "🔬 التحقق الرياضي بـ Kani — qet4_vmm"
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
PASS=0; FAIL=0
for h in "${HARNESSES[@]}"; do
    short="${h##*::}"
    echo -n "🔬 $short ... "
    result=$(cd "$WORK" && ~/.cargo/bin/cargo +nightly-2025-03-02 kani \
        --harness "$h" \
        -Z unstable-options --ignore-global-asm 2>&1 || true)
    if echo "$result" | grep -q "VERIFICATION:- SUCCESSFUL"; then
        echo "✅ PASS"; PASS=$((PASS+1))
    else
        echo "❌ FAIL"
        echo "$result" | grep -E "error|FAILED|check\[" | head -3
        FAIL=$((FAIL+1))
    fi
done
echo ""
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
echo "النتيجة: ✅ $PASS passed  ❌ $FAIL failed"
[ "$FAIL" -eq 0 ] && echo "🏆 كل الإثباتات اجتازت"
exit $FAIL
