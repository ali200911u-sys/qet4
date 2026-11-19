#!/bin/bash
set -uo pipefail
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
WORK="$(mktemp -d /tmp/sched_kani_XXXXX)"
trap "rm -rf $WORK" EXIT
cp -r "$SCRIPT_DIR/src"                 "$WORK/"
cp    "$SCRIPT_DIR/Cargo.toml"          "$WORK/"
cp    "$SCRIPT_DIR/rust-toolchain.toml" "$WORK/"
HARNESSES=(
    "proofs::proof_fsm_blocked_not_running"
    "proofs::proof_priority_dominance"
    "proofs::proof_single_running"
    "proofs::proof_fxsave_alignment"
    "proofs::proof_table_bounds"
)
echo "🔬 التحقق الرياضي بـ Kani — qet4_sched"
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
PASS=0; FAIL=0
for h in "${HARNESSES[@]}"; do
    short="${h##*::}"
    echo -n "🔬 $short ... "
    result=$(cd "$WORK" && ~/.cargo/bin/cargo +nightly-2025-03-02 kani \
        --harness "$h" \
        -Z unstable-options --ignore-global-asm --no-unwinding-checks 2>&1 || true)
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
