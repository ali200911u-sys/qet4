#!/bin/bash
# ═══════════════════════════════════════════════════════════════════════════
# tools/run.sh — تشغيل Qet4 على QEMU عبر UEFI
# ═══════════════════════════════════════════════════════════════════════════
set -e

KERNEL_DIR="$(cd "$(dirname "$0")/.." && pwd)"
DISK_IMG="$KERNEL_DIR/target/x86_64-qet4/debug/disk.img"

# البحث عن OVMF في مواقع شائعة
find_ovmf() {
    for path in \
        /usr/share/ovmf/OVMF.fd \
        /usr/share/edk2/ovmf/OVMF.fd \
        /usr/share/qemu/OVMF.fd \
        /usr/lib/x86_64-linux-gnu/ovmf/OVMF.fd; do
        [ -f "$path" ] && echo "$path" && return 0
    done
    echo "❌ OVMF.fd غير موجود — نصّب: sudo apt install ovmf" >&2
    exit 1
}

OVMF="$(find_ovmf)"

if [ ! -f "$DISK_IMG" ]; then
    echo "❌ disk.img غير موجود — شغّل أولاً: ./tools/build.sh"
    exit 1
fi

echo "🚀 تشغيل Qet4 UEFI على QEMU..."
echo "   OVMF: $OVMF"
echo "   Disk: $DISK_IMG"
echo "   للإيقاف: Ctrl+A ثم X"
echo ""

qemu-system-x86_64 \
    -bios "$OVMF" \
    -drive format=raw,file="$DISK_IMG",if=none,id=esp \
    -device ahci,id=ahci \
    -device ide-hd,drive=esp,bus=ahci.0 \
    -m 256M \
    -smp 2 \
    -no-reboot \
    -no-shutdown \
    -vga std \
    -display gtk \
    -serial stdio \
    -d cpu_reset
