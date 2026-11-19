#!/bin/bash
# arch/pack.sh — تحزيم qet4_arch في أرشيف موحد
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

rm -f arch.zip
zip -r arch.zip arch/ kernel/arch/ \
    --exclude 'arch/target/*' \
    --exclude 'kernel/arch/target/*'

echo "📦 arch.zip ($(du -h arch.zip | cut -f1))"

