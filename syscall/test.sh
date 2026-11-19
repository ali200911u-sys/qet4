#!/bin/bash
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$SCRIPT_DIR/.."
WORK="$(mktemp -d /tmp/syscall_test_XXXXX)"
trap "rm -rf $WORK" EXIT
cp -r "$SCRIPT_DIR/src" "$WORK/"; cp "$SCRIPT_DIR/Cargo.toml" "$WORK/"
mkdir -p "$WORK/cap" "$WORK/ipc"
cp -r "$ROOT/cap/src" "$WORK/cap/"; cp "$ROOT/cap/Cargo.toml" "$WORK/cap/"
cp -r "$ROOT/ipc/src" "$WORK/ipc/"; cp "$ROOT/ipc/Cargo.toml" "$WORK/ipc/"
sed -i "s|path = \"../cap\"|path = \"cap\"|" "$WORK/Cargo.toml"
sed -i "s|path = \"../ipc\"|path = \"ipc\"|" "$WORK/Cargo.toml"
echo "🧪 تشغيل اختبارات qet4_syscall..."
(cd "$WORK" && ~/.cargo/bin/cargo +nightly-2025-03-02 test 2>&1) \
    | grep -E "test .+\.\.\.|test result|FAILED|error\[" | head -25
echo "✅ اكتملت الاختبارات"
