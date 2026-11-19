#!/usr/bin/env bash
# pmm/pack.sh — حزم مجلد pmm في أرشيف zip واستثناء ملفات target
set -euo pipefail

PMM_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$PMM_DIR/.." && pwd)"
OUTPUT_ZIP="$ROOT_DIR/pmm.zip"

echo "🧹 [1/3] حذف الأرشيف القديم إن وجد..."
rm -f "$OUTPUT_ZIP"

echo "📦 [2/3] ضغط مجلد pmm بالكامل (مع استثناء target)..."
cd "$ROOT_DIR"
zip -r "$OUTPUT_ZIP" pmm \
    -x "*/target/*" \
    -x "pmm/target/*" \
    -x "pmm/*/target/*" > /dev/null

echo "🔗 [3/3] تضمين ملفات تكامل الكرنل (kernel/mm/mod.rs & fb.rs)..."
zip -u "$OUTPUT_ZIP" kernel/mm/mod.rs kernel/mm/fb.rs > /dev/null

echo ""
echo "🎉 اكتمل إنشاء الحزمة بنجاح: $OUTPUT_ZIP"
ls -lh "$OUTPUT_ZIP"
