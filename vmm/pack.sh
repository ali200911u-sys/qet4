#!/usr/bin/env bash
# vmm/pack.sh — حزم مجلد vmm في أرشيف zip واستثناء ملفات target
set -euo pipefail

VMM_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$VMM_DIR/.." && pwd)"
OUTPUT_ZIP="$ROOT_DIR/vmm.zip"

echo "🧹 [1/3] حذف الأرشيف القديم إن وجد..."
rm -f "$OUTPUT_ZIP"

echo "📦 [2/3] ضغط مجلد vmm بالكامل (مع استثناء target)..."
cd "$ROOT_DIR"
zip -r "$OUTPUT_ZIP" vmm \
    -x "*/target/*" \
    -x "vmm/target/*" \
    -x "vmm/*/target/*" > /dev/null

echo "🔗 [3/3] تضمين ملف تكامل الكرنل (kernel/mm/vmm.rs)..."
zip -u "$OUTPUT_ZIP" kernel/mm/vmm.rs > /dev/null

echo ""
echo "🎉 اكتمل إنشاء الحزمة بنجاح: $OUTPUT_ZIP"
ls -lh "$OUTPUT_ZIP"
