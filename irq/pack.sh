#!/usr/bin/env bash
# irq/pack.sh — حزم مجلد irq في أرشيف zip واستثناء ملفات target
set -euo pipefail

IRQ_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$IRQ_DIR/.." && pwd)"
OUTPUT_ZIP="$ROOT_DIR/irq.zip"

echo "🧹 [1/3] حذف الأرشيف القديم إن وجد..."
rm -f "$OUTPUT_ZIP"

echo "📦 [2/3] ضغط مجلد irq بالكامل (مع استثناء target)..."
cd "$ROOT_DIR"
zip -r "$OUTPUT_ZIP" irq \
    -x "*/target/*" \
    -x "irq/target/*" \
    -x "irq/*/target/*" > /dev/null

echo "🔗 [3/3] تضمين ملف تكامل الكرنل (kernel/irq/mod.rs)..."
zip -u "$OUTPUT_ZIP" kernel/irq/mod.rs > /dev/null

echo ""
echo "🎉 اكتمل إنشاء الحزمة بنجاح: $OUTPUT_ZIP"
ls -lh "$OUTPUT_ZIP"

