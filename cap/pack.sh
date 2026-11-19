#!/usr/bin/env bash
# cap/pack.sh — حزم مجلد cap في أرشيف zip واستثناء ملفات target
set -euo pipefail

CAP_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$CAP_DIR/.." && pwd)"
OUTPUT_ZIP="$ROOT_DIR/cap.zip"

echo "🧹 [1/3] حذف الأرشيف القديم إن وجد..."
rm -f "$OUTPUT_ZIP"

echo "📦 [2/3] ضغط مجلد cap بالكامل (مع استثناء target)..."
cd "$ROOT_DIR"
zip -r "$OUTPUT_ZIP" cap \
    -x "*/target/*" \
    -x "cap/target/*" \
    -x "cap/*/target/*" > /dev/null

echo "🔗 [3/3] تضمين ملف تكامل الكرنل (kernel/cap/mod.rs)..."
zip -u "$OUTPUT_ZIP" kernel/cap/mod.rs > /dev/null

echo ""
echo "🎉 اكتمل إنشاء الحزمة بنجاح: $OUTPUT_ZIP"
ls -lh "$OUTPUT_ZIP"
