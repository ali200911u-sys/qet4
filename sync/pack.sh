#!/bin/bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
rm -f sync.zip
zip -r sync.zip sync/ kernel/sync/ \
    --exclude 'sync/target/*' \
    --exclude 'kernel/sync/target/*'
echo "📦 sync.zip ($(du -h sync.zip | cut -f1))"
