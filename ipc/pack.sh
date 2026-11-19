#!/usr/bin/env bash
# ipc/pack.sh — حزم مجلد ipc في أرشيف zip واستثناء ملفات target
set -euo pipefail

IPC_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$IPC_DIR/.." && pwd)"
OUTPUT_ZIP="$ROOT_DIR/ipc.zip"

echo "🧹 [1/3] حذف الأرشيف القديم إن وجد..."
rm -f "$OUTPUT_ZIP"

echo "📦 [2/3] ضغط مجلد ipc بالكامل (مع استثناء target)..."
cd "$ROOT_DIR"
zip -r "$OUTPUT_ZIP" ipc \
    -x "*/target/*" \
    -x "ipc/target/*" \
    -x "ipc/*/target/*" > /dev/null

echo "🔗 [3/3] تضمين ملفات تكامل الكرنل (kernel/ipc/mod.rs & kernel/syscall/ipc.rs)..."
zip -u "$OUTPUT_ZIP" kernel/ipc/mod.rs kernel/syscall/ipc.rs > /dev/null

echo ""
echo "🎉 اكتمل إنشاء الحزمة بنجاح: $OUTPUT_ZIP"
ls -lh "$OUTPUT_ZIP"

