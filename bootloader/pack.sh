#!/usr/bin/env bash
# bootloader/pack.sh — حزم البوتلودر وسجلات السيريال واستثناء ملفات target
set -euo pipefail

BOOTLOADER_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$BOOTLOADER_DIR/.." && pwd)"
OUTPUT_ZIP="$ROOT_DIR/bootloader.zip"
SERIAL_DIR="/tmp/neg_elf_tests"

echo "🧹 [1/3] حذف الأرشيف القديم إن وجد..."
rm -f "$OUTPUT_ZIP"

echo "📦 [2/3] ضغط مجلد bootloader (مع استثناء target)..."
cd "$ROOT_DIR"
zip -r "$OUTPUT_ZIP" bootloader \
    -x "*/target/*" \
    -x "bootloader/target/*" \
    -x "bootloader/*/target/*" > /dev/null

echo "📄 [3/3] تضمين سجلات السيريال الفعلية من $SERIAL_DIR..."
if ls "$SERIAL_DIR"/*.serial 1>/dev/null 2>&1; then
    STAGE_DIR="$(mktemp -d)"
    mkdir -p "$STAGE_DIR/serial_logs"
    cp "$SERIAL_DIR"/*.serial "$STAGE_DIR/serial_logs/"
    (cd "$STAGE_DIR" && zip -r "$OUTPUT_ZIP" serial_logs > /dev/null)
    rm -rf "$STAGE_DIR"
    echo "   ✅ تم تضمين ملفات .serial بنجاح داخل الأرشيف."
else
    echo "   ⚠️ لم يُعثر على ملفات .serial في $SERIAL_DIR (شغّل الاختبارات أولاً)."
fi

echo ""
echo "🎉 اكتمل إنشاء الحزمة الشاملة: $OUTPUT_ZIP"
ls -lh "$OUTPUT_ZIP"
