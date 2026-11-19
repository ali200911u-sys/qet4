#!/bin/bash
# سكريبت لضغط ملفات النواة Qet4
echo "Packing Qet4 Kernel..."
rm -f qet4-kernel.zip

zip -r qet4-kernel.zip . \
    -x "website/*" \
    -x "docs/*" \
    -x "*/docs/*" \
    -x "target/*" \
    -x "*/target/*" \
    -x ".git/*" \
    -x "*.zip"

echo -e "\n✅ Done! Archive created: qet4-kernel.zip"
echo -n "📦 Archive Size: "
du -sh qet4-kernel.zip | cut -f1
