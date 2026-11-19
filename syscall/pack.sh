#!/usr/bin/env bash
# syscall/pack.sh — حزم مجلد syscall في أرشيف zip واستثناء ملفات target
set -euo pipefail

SYSCALL_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$SYSCALL_DIR/.." && pwd)"
OUTPUT_ZIP="$ROOT_DIR/syscall.zip"

echo "🧹 [1/3] حذف الأرشيف القديم إن وجد..."
rm -f "$OUTPUT_ZIP"

echo "📦 [2/3] ضغط مجلد syscall بالكامل (مع استثناء target)..."
cd "$ROOT_DIR"
zip -r "$OUTPUT_ZIP" syscall \
    -x "*/target/*" \
    -x "syscall/target/*" \
    -x "syscall/*/target/*" > /dev/null

echo "🔗 [3/3] تضمين ملفات تكامل الكرنل (kernel/syscall/ & kernel/ipc/syscall_numbers.rs)..."
zip -r "$OUTPUT_ZIP" kernel/syscall kernel/ipc/syscall_numbers.rs > /dev/null

echo ""
echo "🎉 اكتمل إنشاء الحزمة بنجاح: $OUTPUT_ZIP"
ls -lh "$OUTPUT_ZIP"

