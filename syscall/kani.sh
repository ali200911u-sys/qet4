#!/bin/bash
set -uo pipefail
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$SCRIPT_DIR/.."
WORK="$(mktemp -d /tmp/syscall_kani_XXXXX)"
trap "rm -rf $WORK" EXIT
cp -r "$SCRIPT_DIR/src" "$WORK/"; cp "$SCRIPT_DIR/Cargo.toml" "$WORK/"; cp "$SCRIPT_DIR/rust-toolchain.toml" "$WORK/"
mkdir -p "$WORK/cap" "$WORK/ipc"
cp -r "$ROOT/cap/src" "$WORK/cap/"; cp "$ROOT/cap/Cargo.toml" "$WORK/cap/"
cp -r "$ROOT/ipc/src" "$WORK/ipc/"; cp "$ROOT/ipc/Cargo.toml" "$WORK/ipc/"
sed -i "s|path = \"../cap\"|path = \"cap\"|" "$WORK/Cargo.toml"
sed -i "s|path = \"../ipc\"|path = \"ipc\"|" "$WORK/Cargo.toml"
HARNESSES=("proofs::proof_unknown_syscall_rejection" "proofs::proof_kernel_pointer_sanitization" "proofs::proof_pointer_overflow_safety" "proofs::proof_capability_enforcement" "proofs::proof_dispatch_determinism")
echo "🔬 التحقق الرياضي بـ Kani — qet4_syscall"
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
PASS=0; FAIL=0
for h in "${HARNESSES[@]}"; do
    short="${h##*::}"; echo -n "🔬 $short ... "
    result=$(cd "$WORK" && ~/.cargo/bin/cargo +nightly-2025-03-02 kani --harness "$h" -Z unstable-options --ignore-global-asm --no-unwinding-checks 2>&1 || true)
    if echo "$result" | grep -q "VERIFICATION:- SUCCESSFUL"; then echo "✅ PASS"; PASS=$((PASS+1))
    else echo "❌ FAIL"; echo "$result" | grep -E "error|FAILED|check\[" | head -3; FAIL=$((FAIL+1)); fi
done
echo ""; echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
echo "النتيجة: ✅ $PASS passed  ❌ $FAIL failed"
[ "$FAIL" -eq 0 ] && echo "🏆 كل الإثباتات اجتازت"
exit $FAIL
