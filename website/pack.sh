#!/usr/bin/env bash
# website/pack.sh — حزم موقع وتوثيق كيت4 في أرشيف zip نظيف
set -euo pipefail

WEBSITE_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$WEBSITE_DIR/.." && pwd)"
OUTPUT_ZIP="$ROOT_DIR/website.zip"

echo "🧹 [1/3] حذف الأرشيف القديم إن وجد..."
rm -f "$OUTPUT_ZIP"

echo "📦 [2/3] ضغط مجلد website بالكامل..."
cd "$ROOT_DIR"
zip -r "$OUTPUT_ZIP" website \
    -x "website/__pycache__/*" \
    -x "website/**/__pycache__/*" \
    -x "website/.git*" > /dev/null

echo "🎉 [3/3] اكتمل إنشاء حزمة الموقع بنجاح: $OUTPUT_ZIP"
ls -lh "$OUTPUT_ZIP"
