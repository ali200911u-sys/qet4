#!/usr/bin/env bash
# elf/pack.sh — حزم مجلد elf في أرشيف zip واستثناء ملفات target
set -euo pipefail

ELF_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$ELF_DIR/.." && pwd)"
OUTPUT_ZIP="$ROOT_DIR/elf.zip"

echo "🧹 [1/3] حذف الأرشيف القديم إن وجد..."
rm -f "$OUTPUT_ZIP"

echo "📦 [2/3] ضغط مجلد elf بالكامل (مع استثناء target)..."
cd "$ROOT_DIR"
zip -r "$OUTPUT_ZIP" elf \
    -x "*/target/*" \
    -x "elf/target/*" \
    -x "elf/*/target/*" > /dev/null

echo "🔗 [3/3] تضمين ملف تكامل الكرنل (kernel/elf/mod.rs)..."
zip -u "$OUTPUT_ZIP" kernel/elf/mod.rs > /dev/null

echo ""
echo "🎉 اكتمل إنشاء الحزمة بنجاح: $OUTPUT_ZIP"
ls -lh "$OUTPUT_ZIP"

