#!/usr/bin/env bash
# heap/pack.sh — حزم مجلد heap في أرشيف zip واستثناء ملفات target
set -euo pipefail

HEAP_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$HEAP_DIR/.." && pwd)"
OUTPUT_ZIP="$ROOT_DIR/heap.zip"

echo "🧹 [1/3] حذف الأرشيف القديم إن وجد..."
rm -f "$OUTPUT_ZIP"

echo "📦 [2/3] ضغط مجلد heap بالكامل (مع استثناء target)..."
cd "$ROOT_DIR"
zip -r "$OUTPUT_ZIP" heap \
    -x "*/target/*" \
    -x "heap/target/*" \
    -x "heap/*/target/*" > /dev/null

echo "🔗 [3/3] تضمين ملف تكامل الكرنل (kernel/mm/heap.rs)..."
zip -u "$OUTPUT_ZIP" kernel/mm/heap.rs > /dev/null

echo ""
echo "🎉 اكتمل إنشاء الحزمة بنجاح: $OUTPUT_ZIP"
ls -lh "$OUTPUT_ZIP"
