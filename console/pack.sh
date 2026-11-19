#!/bin/bash
# console/pack.sh — تحزيم qet4_console في أرشيف موحد
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

rm -f console.zip
zip -r console.zip console/ kernel/drivers/ \
    --exclude 'console/target/*' \
    --exclude 'kernel/drivers/target/*'

echo "📦 console.zip ($(du -h console.zip | cut -f1))"

