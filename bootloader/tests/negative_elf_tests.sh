#!/bin/bash
# bootloader/tests/negative_elf_tests.sh — v3
# اختبار رفض ملفات ELF المعطوبة عبر QEMU + OVMF

QEMU="${1:-qemu-system-x86_64}"
OVMF="${2:-/usr/share/ovmf/OVMF.fd}"
BOOTLOADER="$(dirname "$0")/../target/x86_64-unknown-uefi/debug/qet4-bootloader.efi"
WORK="/tmp/neg_elf_tests"
PASS=0
FAIL=0

mkdir -p "$WORK"

# ── دالة التشغيل والمطابقة ──────────────────────────────────────────────────
run_and_expect() {
    local disk="$1"
    local expected="$2"
    local name="$3"
    local slug="${name// /_}"

    timeout 35 "$QEMU" \
        -machine q35 \
        -m 512M \
        -bios "$OVMF" \
        -drive "format=raw,file=$disk" \
        -serial "file:$WORK/${slug}.serial" \
        -display none \
        -no-reboot 2>/dev/null || true

    # تنقية رموز ANSI/CSI الكاملة من OVMF
    if sed 's/\x1b\[[0-9;=?]*[A-Za-z]//g' "$WORK/${slug}.serial" 2>/dev/null \
        | tr -d '\r' \
        | grep -q "$expected" 2>/dev/null; then
        echo "  OK  $name"
        echo "      -> found: \"$expected\""
        PASS=$((PASS + 1))
    else
        echo "  FAIL  $name"
        echo "        -> not found: \"$expected\""
        echo "        -> log: $WORK/${slug}.serial"
        FAIL=$((FAIL + 1))
    fi
}

# ── دالة إنشاء disk image (GPT + ESP + FAT32) ───────────────────────────────
make_disk() {
    local name="$1"
    local elf="$2"
    local disk="$WORK/${name}.img"
    local mnt="$WORK/mnt_${name}"

    # توجيه كل مخرجات الأوامر إلى stderr لضمان أن stdout يحتوي فقط على مسار الـ disk
    {
        dd if=/dev/zero of="$disk" bs=1M count=128
        parted -s "$disk" mklabel gpt mkpart ESP fat32 1MiB 127MiB set 1 esp on

        local loop
        loop=$(losetup --find --show --partscan "$disk")
        mkfs.fat -F 32 "${loop}p1"
        mkdir -p "$mnt"
        mount "${loop}p1" "$mnt"
        mkdir -p "$mnt/EFI/BOOT"
        cp "$BOOTLOADER" "$mnt/EFI/BOOT/BOOTX64.EFI"
        cp "$elf"         "$mnt/qet4.elf"
        umount "$mnt"
        losetup -d "$loop"
    } 2>/dev/null 1>/dev/null

    echo "$disk"
}

# ── التحقق من المتطلبات ──────────────────────────────────────────────────────
echo ""
echo "================================="
echo " Negative ELF Tests - v3"
echo "================================="

REAL_ELF="$(dirname "$0")/../../target/x86_64-qet4/debug/qet4.elf"
if [[ ! -f "$REAL_ELF" ]]; then
    echo "  ERROR: qet4.elf not found at: $REAL_ELF"
    exit 1
fi
if [[ ! -f "$BOOTLOADER" ]]; then
    echo "  ERROR: bootloader not found at: $BOOTLOADER"
    exit 1
fi
if [[ ! -f "$OVMF" ]]; then
    echo "  ERROR: OVMF not found at: $OVMF"
    exit 1
fi

echo ""

# ── [0] الاختبار الضابط ─────────────────────────────────────────────────────
echo "  [0] Control test (valid qet4.elf)"
DISK_REAL=$(make_disk "control_real" "$REAL_ELF")
run_and_expect "$DISK_REAL" "ELF: loaded OK" "control test"

if [[ $FAIL -gt 0 ]]; then
    echo ""
    echo "  ABORT: control test failed - check QEMU/OVMF"
    exit 1
fi

echo ""
echo "  [1-4] Malformed ELF tests"

# ── [1] bad_paddr: عنوان فوق 32MB (KERNEL_AREA_END الجديد) ──────────────────
# ELF64 PH[0].p_paddr: offset = 0x40 (ELF header) + 0x18 (p_paddr in PH) = 0x58
# 64MB = 0x04000000 → little-endian: 00 00 00 04 00 00 00 00
BAD_PADDR="$WORK/bad_paddr.elf"
cp "$REAL_ELF" "$BAD_PADDR"
printf '\x00\x00\x00\x04\x00\x00\x00\x00' \
    | dd of="$BAD_PADDR" bs=1 seek=$((0x58)) conv=notrunc 2>/dev/null
DISK=$(make_disk "bad_paddr" "$BAD_PADDR")
run_and_expect "$DISK" "beyond kernel area" "bad_paddr (paddr=64MB)"

# ── [2] bad_align: عنوان غير محاذٍ ───────────────────────────────────────────
BAD_ALIGN="$WORK/bad_align.elf"
cp "$REAL_ELF" "$BAD_ALIGN"
printf '\x01\x00\x10\x00\x00\x00\x00\x00' \
    | dd of="$BAD_ALIGN" bs=1 seek=$((0x58)) conv=notrunc 2>/dev/null
DISK=$(make_disk "bad_align" "$BAD_ALIGN")
run_and_expect "$DISK" "not 4096-byte page aligned" "bad_align (paddr=0x100001)"

# ── [3] truncated: ملف مقطوع ─────────────────────────────────────────────────
TRUNCATED="$WORK/truncated.elf"
cp "$REAL_ELF" "$TRUNCATED"
truncate -s 32 "$TRUNCATED"
DISK=$(make_disk "truncated" "$TRUNCATED")
run_and_expect "$DISK" "truncated" "truncated.elf (32 bytes)"

# ── [4] bad_magic: magic bytes خاطئة ─────────────────────────────────────────
BAD_MAGIC="$WORK/bad_magic.elf"
cp "$REAL_ELF" "$BAD_MAGIC"
printf '\xDE\xAD\xBE\xEF' \
    | dd of="$BAD_MAGIC" bs=1 seek=0 conv=notrunc 2>/dev/null
DISK=$(make_disk "bad_magic" "$BAD_MAGIC")
run_and_expect "$DISK" "invalid ELF magic" "bad_magic.elf"

# ── النتيجة ───────────────────────────────────────────────────────────────────
echo ""
echo "================================="
echo "  Result: $PASS PASS | $FAIL FAIL"
echo "================================="

if [[ $FAIL -gt 0 ]]; then
    echo "  Logs: $WORK/"
    exit 1
fi
echo "  All rejection messages verified in QEMU"
