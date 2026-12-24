#!/usr/bin/env bash
# website/pack.sh — حزم موقع وتوثيق كيت4 في أرشيف zip نظيف ومباشر لـ Cloudflare Pages
set -euo pipefail

WEBSITE_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$WEBSITE_DIR/.." && pwd)"
DIST_DIR="$WEBSITE_DIR/dist"
OUTPUT_ZIP="$ROOT_DIR/website.zip"
FULL_ZIP="$ROOT_DIR/website-full.zip"

echo "🧹 [1/3] تنظيف الأرشيفات القديمة..."
rm -f "$OUTPUT_ZIP" "$FULL_ZIP"

echo "📦 [2/3] ضغط محتويات dist/ مباشرة في website.zip (جاهز فوراً لـ Cloudflare Pages Direct Upload)..."
cd "$DIST_DIR"
zip -r "$OUTPUT_ZIP" . -x "*.git*" > /dev/null

echo "📦 [3/3] إنشاء نسخة احتياطية شاملة للمشروع website-full.zip..."
cd "$ROOT_DIR"
zip -r "$FULL_ZIP" website \
    -x "website/__pycache__/*" \
    -x "website/**/__pycache__/*" \
    -x "website/.git*" > /dev/null

echo "🎉 اكتمل إنشاء الحزم بنجاح:"
echo "  1) حزمة الرفع المباشر لكلاود فلير: $OUTPUT_ZIP"
ls -lh "$OUTPUT_ZIP"
echo "  2) حزمة المصدر الشاملة: $FULL_ZIP"
ls -lh "$FULL_ZIP"

