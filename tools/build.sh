#!/bin/bash
# ═══════════════════════════════════════════════════════════════════════════
# tools/build.sh — Qet4 UEFI Build System
#
# الاستخدام:
#   ./tools/build.sh           # بناء كامل
#   ./tools/build.sh --abi-test # بناء + تشغيل ABI self-test
#
# المخرجات:
#   target/x86_64-qet4/debug/qet4.elf     — ملف النواة
#   target/x86_64-unknown-uefi/debug/      — ملف البوتلودر .efi
#   target/x86_64-qet4/debug/disk.img     — صورة قرص UEFI جاهزة للتشغيل
# ═══════════════════════════════════════════════════════════════════════════
set -euo pipefail

# استخدم cargo من rustup (nightly) لا cargo الـ system (stable)
export PATH="$HOME/.cargo/bin:$PATH"
CARGO="$HOME/.cargo/bin/cargo"

# مسارات مطلقة — تعمل من أي مجلد استدعاء
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
KERNEL_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
QOS_DIR="$(cd "$KERNEL_DIR/../tamra" && pwd)"
INIT_DIR="$QOS_DIR/services/init"
DISP_DIR="$QOS_DIR/services/display_server"
VFS_DIR="$QOS_DIR/services/vfs_server"
INPUT_DIR="$QOS_DIR/services/input_server"
SPIN_DIR="$KERNEL_DIR/tests/spin"
DEMO_DIR="$QOS_DIR/services/demo_app"
NS_DIR="$QOS_DIR/services/name_server"
NVME_DIR="$QOS_DIR/services/nvme_driver"

# مسارات البناء
KERNEL_TARGET="x86_64-qet4"
BOOT_TARGET="x86_64-unknown-uefi"
BUILD_DIR="$KERNEL_DIR/target/$KERNEL_TARGET/debug"
BOOT_BUILD="$KERNEL_DIR/bootloader/target/$BOOT_TARGET/debug"
DISK_IMG="$BUILD_DIR/disk.img"

# ── التحقق من الأدوات المطلوبة ──────────────────────────────────────────
check_tools() {
    local missing=0
    for tool in nasm ld.lld-19 mtools mformat; do
        if ! command -v "$tool" &>/dev/null; then
            echo "❌ أداة مفقودة: $tool"
            missing=1
        fi
    done
    # البحث عن OVMF
    OVMF_PATH=""
    for p in /usr/share/ovmf/OVMF.fd /usr/share/edk2/ovmf/OVMF.fd \
              /usr/share/qemu/OVMF.fd /usr/lib/x86_64-linux-gnu/ovmf/OVMF.fd; do
        if [ -f "$p" ]; then OVMF_PATH="$p"; break; fi
    done
    if [ -z "$OVMF_PATH" ]; then
        echo "❌ OVMF.fd غير موجود — نصّب: sudo apt install ovmf"
        missing=1
    fi
    if [ "$missing" -eq 1 ]; then
        echo "   لتثبيت الأدوات: sudo apt install nasm mtools dosfstools ovmf"
        exit 1
    fi
}

check_tools

# ══════════════════════════════════════════════════════════════════════════
# [0] التحقق الرسمي (Formal Verification) — يجب أن تجتاز قبل البناء
# ══════════════════════════════════════════════════════════════════════════
# لتخطّي التحقق: ./tools/build.sh --skip-verify
SKIP_VERIFY=0
for arg in "$@"; do
    [ "$arg" = "--skip-verify" ] && SKIP_VERIFY=1
done

if [ "$SKIP_VERIFY" -eq 0 ] && command -v cargo-kani &>/dev/null; then
    echo "🔬 [0/9] تشغيل التحقق الرسمي (Kani)..."
    PROOFS_DIR="$KERNEL_DIR/bootloader/proofs"
    KANI_FLAGS="-Z unstable-options --ignore-global-asm"
    KANI_HARNESSES=(
        # ELF Proofs
        verify_elf_bounds verify_elf_bss_zero
        verify_elf_termination verify_elf_magic_check
        # MMAP Proofs
        verify_mmap_bounds verify_mmap_no_overflow
        verify_mmap_termination verify_mmap_classification_complete
        # GOP Proofs
        verify_gop_no_overflow verify_gop_page_count
        verify_gop_alignment verify_gop_no_overlap_with_kernel
        verify_gop_virt_addr_calc
        # Handover Invariants
        verify_rsp_alignment verify_rdi_boot_info_valid
        verify_stack_no_overlap_boot_info verify_entry_point_in_kernel_range
        # FSM Proofs
        verify_fsm_exit_before_jump verify_fsm_error_terminates
        verify_fsm_determinism verify_fsm_no_shortcut_to_final
        # Refinement Proofs
        verify_refinement_ceiling_div verify_refinement_elf_segment
        verify_refinement_memory_classify verify_refinement_rsp_align
    )
    KANI_PASS=0; KANI_FAIL=0

    # مسح cache Kani القديم لتجنب E0152 من build-std مختلط
    rm -rf "$PROOFS_DIR/target/kani"

    cd "$PROOFS_DIR"
    for harness in "${KANI_HARNESSES[@]}"; do
        RESULT=$(~/.cargo/bin/cargo +nightly-2026-08-01 kani \
            --harness "$harness" \
            $KANI_FLAGS 2>&1)
        if echo "$RESULT" | grep -q "VERIFICATION:- SUCCESSFUL"; then
            KANI_PASS=$((KANI_PASS+1))
        else
            echo "  ❌ FAIL: $harness"
            KANI_FAIL=$((KANI_FAIL+1))
        fi
    done
    cd "$KERNEL_DIR"
    echo "   ✅ $KANI_PASS passed  ❌ $KANI_FAIL failed"
    if [ "$KANI_FAIL" -gt 0 ]; then
        echo "🛑 البناء مرفوض: فشل $KANI_FAIL إثبات — لا يُبنى qet4-bootloader.efi"
        exit 1
    fi
    echo "   🏆 كل الإثباتات اجتازت — البناء مُصرَّح به"
elif [ "$SKIP_VERIFY" -eq 1 ]; then
    echo "⚠️  [0/9] تخطّي التحقق الرسمي (--skip-verify)"
else
    echo "ℹ️  [0/9] cargo-kani غير مثبّت — تخطّي التحقق"
    echo "         لتثبيته: cargo install --locked kani-verifier && cargo kani setup"
fi

# ══════════════════════════════════════════════════════════════════════════
# [1-4] بناء userspace services
# ══════════════════════════════════════════════════════════════════════════

echo "🔨 [1/9] بناء init (PID 1 Service)..."
(cd "$INIT_DIR" && $CARGO build --release -Z json-target-spec)

echo "🔨 [2/9] بناء display_server (PID 3 Service)..."
(cd "$DISP_DIR" && $CARGO build --release -Z json-target-spec)

echo "🔨 [3/9] بناء vfs_server (PID 2 Service)..."
(cd "$VFS_DIR" && $CARGO build --release -Z json-target-spec)

echo "🔨 [4/9] بناء input_server + demo_app + name_server + nvme_driver..."
(cd "$INPUT_DIR" && $CARGO build --release -Z json-target-spec)
(cd "$DEMO_DIR"  && $CARGO build --release -Z json-target-spec)
(cd "$NS_DIR"    && $CARGO build --release -Z json-target-spec)
(cd "$NVME_DIR"  && $CARGO build --release -Z json-target-spec)

# ══════════════════════════════════════════════════════════════════════════
# [5] بناء Rust kernel
# ══════════════════════════════════════════════════════════════════════════

echo "🔨 [5/9] بناء Rust kernel..."
cd "$KERNEL_DIR"
$CARGO build -Z json-target-spec

# ══════════════════════════════════════════════════════════════════════════
# [6] تجميع Assembly (syscall_entry + context_switch)
# ══════════════════════════════════════════════════════════════════════════

echo "🔧 [6/9] تجميع Assembly..."
nasm -f elf64 boot/x86_64/syscall_entry.asm  -o "$BUILD_DIR/syscall_entry.o"
nasm -f elf64 boot/x86_64/context_switch.asm -o "$BUILD_DIR/context_switch.o"

# ══════════════════════════════════════════════════════════════════════════
# [7] ربط النواة (Kernel ELF)
# ══════════════════════════════════════════════════════════════════════════

echo "🔗 [7/9] ربط الكرنل..."
ld.lld-19 \
    -T boot/linker.ld \
    "$BUILD_DIR/syscall_entry.o" \
    "$BUILD_DIR/context_switch.o" \
    "$BUILD_DIR/libqet4.a" \
    -o "$BUILD_DIR/qet4.elf"

# ══════════════════════════════════════════════════════════════════════════
# [8] بناء UEFI Bootloader
# ══════════════════════════════════════════════════════════════════════════

echo "🔨 [8/9] بناء UEFI Bootloader..."
cd "$KERNEL_DIR/bootloader"
$CARGO build \
    --target x86_64-unknown-uefi \
    -Z build-std=core,compiler_builtins \
    -Z build-std-features=compiler-builtins-mem

EFI_FILE="$BOOT_BUILD/qet4-bootloader.efi"
if [ ! -f "$EFI_FILE" ]; then
    echo "❌ EFI file not found: $EFI_FILE"
    echo "   تحقق من اسم الـ binary في bootloader/Cargo.toml"
    exit 1
fi

# ══════════════════════════════════════════════════════════════════════════
# [9] إنشاء صورة القرص (FAT32 ESP)
# ══════════════════════════════════════════════════════════════════════════

echo "💿 [9/9] إنشاء صورة قرص UEFI (FAT32)..."

# إنشاء صورة قرص فارغة 64MB
DISK_SIZE_MB=64
dd if=/dev/zero of="$DISK_IMG" bs=1M count=$DISK_SIZE_MB status=none

# تهيئة FAT32 عبر mformat (جزء من mtools)
mformat -i "$DISK_IMG" -F -v "QET4ESP" ::

# إنشاء هيكل الدليل UEFI
mmd -i "$DISK_IMG" ::/EFI          2>/dev/null || true
mmd -i "$DISK_IMG" ::/EFI/BOOT     2>/dev/null || true

# نسخ البوتلودر — يجب أن يكون في المسار المعياري UEFI
mcopy -i "$DISK_IMG" "$EFI_FILE" ::/EFI/BOOT/BOOTX64.EFI

# نسخ الكرنل — البوتلودر يقرأه من /qet4.elf
mcopy -i "$DISK_IMG" "$BUILD_DIR/qet4.elf" ::/qet4.elf

# نسخ startup.nsh لتشغيل البوتلودر تلقائياً من أي UEFI Shell
printf '\\EFI\\BOOT\\BOOTX64.EFI\r\n' > /tmp/startup.nsh
mcopy -i "$DISK_IMG" /tmp/startup.nsh ::/startup.nsh

# ── ملخص ────────────────────────────────────────────────────────────────

echo ""
echo "✅ البناء اكتمل!"
echo "   ELF:    $BUILD_DIR/qet4.elf"
echo "   EFI:    $EFI_FILE"
echo "   Disk:   $DISK_IMG"
echo "   OVMF:   $OVMF_PATH"
echo ""
echo "   لتشغيل QEMU: ./tools/run.sh"

# ══════════════════════════════════════════════════════════════════════════
# ABI self-test (يتفعّل عند --abi-test)
# ══════════════════════════════════════════════════════════════════════════

if [[ "${1:-}" == "--abi-test" ]]; then
    ABI_BUILD_DIR="$KERNEL_DIR/target/${KERNEL_TARGET}-abi/debug"
    ABI_BOOT_DIR="$KERNEL_DIR/bootloader/target/${BOOT_TARGET}-abi/debug"
    mkdir -p "$ABI_BUILD_DIR"

    echo ""
    echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
    echo "🔬 ABI Self-Test Build"
    echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"

    echo "🔨 [A0] spin companion..."
    (cd "$SPIN_DIR" && $CARGO build --release -Z json-target-spec)

    echo "🔨 [A1] init + abi-selftest..."
    (cd "$INIT_DIR" && $CARGO build --release -Z json-target-spec \
        --features abi-selftest --target-dir target_abi)

    echo "🔨 [A2] input_server + abi-selftest..."
    (cd "$INPUT_DIR" && $CARGO build --release -Z json-target-spec \
        --features abi-selftest --target-dir target_abi)

    echo "🔨 [C] kernel + abi-test-input..."
    cd "$KERNEL_DIR"
    $CARGO build -Z json-target-spec --features abi-test-input

    echo "🔧 [D] Assembly (ABI stub)..."
    nasm -f elf64 boot/x86_64/syscall_entry.asm  -o "$BUILD_DIR/syscall_entry.o"
    nasm -f elf64 boot/x86_64/context_switch.asm -o "$BUILD_DIR/context_switch.o"

    echo "🔗 [E] Linking abi-test binary..."
    ABI_ELF="$ABI_BUILD_DIR/qet4_abitest.elf"
    ld.lld-19 \
        -T boot/linker.ld \
        "$BUILD_DIR/syscall_entry.o" \
        "$BUILD_DIR/context_switch.o" \
        "$BUILD_DIR/libqet4.a" \
        -o "$ABI_ELF"

    echo "🔨 [F] بناء UEFI Bootloader (ABI test)..."
    cd "$KERNEL_DIR/bootloader"
    $CARGO build --target x86_64-unknown-uefi \
        -Z build-std=core,compiler_builtins \
        -Z build-std-features=compiler-builtins-mem

    echo "💿 [G] Building abi-test disk image..."
    ABI_DISK="$ABI_BUILD_DIR/qet4-abitest.img"
    dd if=/dev/zero of="$ABI_DISK" bs=1M count=64 status=none
    mformat -i "$ABI_DISK" -F -v "QET4ABI" ::
    mmd  -i "$ABI_DISK" ::/EFI          2>/dev/null || true
    mmd  -i "$ABI_DISK" ::/EFI/BOOT     2>/dev/null || true
    mcopy -i "$ABI_DISK" "$EFI_FILE"  ::/EFI/BOOT/BOOTX64.EFI
    mcopy -i "$ABI_DISK" "$ABI_ELF"   ::/qet4.elf
    mcopy -i "$ABI_DISK" /tmp/startup.nsh ::/startup.nsh

    echo ""
    echo "🚀 [H] Running QEMU ABI test..."
    LOG="$(mktemp)"
    qemu-system-x86_64 \
        -bios "$OVMF_PATH" \
        -drive format=raw,file="$ABI_DISK",if=none,id=esp \
        -device ahci,id=ahci \
        -device ide-hd,drive=esp,bus=ahci.0 \
        -display none \
        -monitor none \
        -serial "file:$LOG" \
        -no-reboot \
        -m 128M &
    QEMU_PID=$!

    TIMEOUT=30
    RESULT="TIMEOUT"
    for _ in $(seq 1 $((TIMEOUT * 10))); do
        sleep 0.1
        if ! kill -0 "$QEMU_PID" 2>/dev/null; then
            RESULT="QEMU_EXITED"; break
        fi
        if grep -q "ABI self-test OK" "$LOG" 2>/dev/null; then
            RESULT="PASS"; kill "$QEMU_PID" 2>/dev/null || true; break
        fi
        if grep -q "FATAL: ABI" "$LOG" 2>/dev/null; then
            RESULT="FAIL"; kill "$QEMU_PID" 2>/dev/null || true; break
        fi
    done

    wait "$QEMU_PID" 2>/dev/null || true
    rm -f "$LOG"

    echo ""
    case "$RESULT" in
        PASS)    echo "✅ ABI self-test PASSED" ;;
        FAIL)    echo "❌ ABI self-test FAILED"; exit 1 ;;
        TIMEOUT) echo "⚠️  ABI self-test INCONCLUSIVE (timeout ${TIMEOUT}s)"; exit 1 ;;
        QEMU_EXITED) echo "⚠️  QEMU exited prematurely"; exit 1 ;;
    esac
fi
