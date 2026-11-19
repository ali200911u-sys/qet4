#!/usr/bin/env bash
# sched/pack.sh — حزم مجلد sched في أرشيف zip واستثناء ملفات target
set -euo pipefail

SCHED_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$SCHED_DIR/.." && pwd)"
OUTPUT_ZIP="$ROOT_DIR/sched.zip"

echo "🧹 [1/3] حذف الأرشيف القديم إن وجد..."
rm -f "$OUTPUT_ZIP"

echo "📦 [2/3] ضغط مجلد sched بالكامل (مع استثناء target)..."
cd "$ROOT_DIR"
zip -r "$OUTPUT_ZIP" sched \
    -x "*/target/*" \
    -x "sched/target/*" \
    -x "sched/*/target/*" > /dev/null

echo "🔗 [3/3] تضمين ملفات تكامل الكرنل (kernel/sched/mod.rs & boot/context_switch.asm)..."
zip -u "$OUTPUT_ZIP" kernel/sched/mod.rs boot/context_switch.asm > /dev/null

echo ""
echo "🎉 اكتمل إنشاء الحزمة بنجاح: $OUTPUT_ZIP"
ls -lh "$OUTPUT_ZIP"
