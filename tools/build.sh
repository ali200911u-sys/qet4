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
ABI_INIT_DIR="$KERNEL_DIR/tests/abi_init"
SPIN_DIR="$KERNEL_DIR/tests/spin"
EXIT_TEST_DIR="$KERNEL_DIR/tests/exit_test"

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
    echo "🔬 [0/6] تشغيل التحقق الرسمي (Kani — 43 إثباتاً بالتوازي)..."
    PROOFS_DIR="$KERNEL_DIR/bootloader/proofs"
    KANI_FLAGS="-Z unstable-options --ignore-global-asm --output-format terse -j"

    # مسح cache Kani القديم لتجنب E0152 من build-std مختلط
    rm -rf "$PROOFS_DIR/target/kani"

    KANI_OK=1
    if ! (cd /tmp && ~/.cargo/bin/cargo +nightly-2026-08-01 kani \
        --manifest-path "$PROOFS_DIR/Cargo.toml" \
        $KANI_FLAGS); then
        KANI_OK=0
    fi
    if [ "$KANI_OK" -eq 0 ]; then
        echo "🛑 البناء مرفوض: فشل التحقق الرسمي Kani — لا يُبنى qet4-bootloader.efi"
        exit 1
    fi
    echo "   🏆 كل الإثباتات اجتازت — البناء مُصرَّح به"
elif [ "$SKIP_VERIFY" -eq 1 ]; then
    echo "⚠️  [0/6] تخطّي التحقق الرسمي (--skip-verify)"
else
    echo "ℹ️  [0/6] cargo-kani غير مثبّت — تخطّي التحقق"
    echo "         لتثبيته: cargo install --locked kani-verifier && cargo kani setup"
fi

# ══════════════════════════════════════════════════════════════════════════
# [1-4] بناء Rust kernel + Assembly + Bootloader
# ══════════════════════════════════════════════════════════════════════════

echo "🔨 [1/5] بناء Rust kernel..."
cd "$KERNEL_DIR"
$CARGO build -Z json-target-spec

echo "🔧 [2/5] تجميع Assembly..."
mkdir -p "$BUILD_DIR"
nasm -f elf64 boot/x86_64/syscall_entry.asm  -o "$BUILD_DIR/syscall_entry.o"
nasm -f elf64 boot/x86_64/context_switch.asm -o "$BUILD_DIR/context_switch.o"

echo "🔗 [3/5] ربط الكرنل..."
ld.lld-19 \
    -T boot/linker.ld \
    --pie \
    "$BUILD_DIR/syscall_entry.o" \
    "$BUILD_DIR/context_switch.o" \
    "$BUILD_DIR/libqet4.a" \
    -o "$BUILD_DIR/qet4.elf"

echo "🔨 [4/5] بناء UEFI Bootloader (SHA-256 + Ed25519)..."
QET4_KERNEL_SHA256="$(sha256sum "$BUILD_DIR/qet4.elf" | awk '{print $1}')"
echo "   🔐 Kernel SHA-256: $QET4_KERNEL_SHA256"

ED25519_KEY="$KERNEL_DIR/target/ed25519_dev.pem"
if [ ! -f "$ED25519_KEY" ]; then
    openssl genpkey -algorithm Ed25519 -out "$ED25519_KEY"
    chmod 600 "$ED25519_KEY"
fi
QET4_ED25519_PUBKEY="$(openssl pkey -in "$ED25519_KEY" -pubout -outform DER 2>/dev/null | tail -c 32 | python3 -c "import sys; print(sys.stdin.buffer.read().hex())")"
openssl pkeyutl -sign -inkey "$ED25519_KEY" -rawin -in "$BUILD_DIR/qet4.elf" -out "$BUILD_DIR/qet4.sig"
echo "   🔏 Ed25519 PubKey: $QET4_ED25519_PUBKEY"

cd "$KERNEL_DIR/bootloader"
QET4_KERNEL_SHA256="$QET4_KERNEL_SHA256" QET4_ED25519_PUBKEY="$QET4_ED25519_PUBKEY" $CARGO build \
    --target x86_64-unknown-uefi \
    -Z build-std=core,compiler_builtins \
    -Z build-std-features=compiler-builtins-mem

EFI_FILE="$BOOT_BUILD/qet4-bootloader.efi"
if [ ! -f "$EFI_FILE" ]; then
    echo "❌ EFI file not found: $EFI_FILE"
    echo "   تحقق من اسم الـ binary في bootloader/Cargo.toml"
    exit 1
fi

echo "💿 [5/5] إنشاء صورة قرص UEFI (FAT32)..."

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

# نسخ الكرنل + التوقيع الرقمي Ed25519
mcopy -i "$DISK_IMG" "$BUILD_DIR/qet4.elf" ::/qet4.elf
mcopy -i "$DISK_IMG" "$BUILD_DIR/qet4.sig" ::/qet4.sig

# اختياري: نسخ initramfs.img إذا حُدّد خارجياً (أو وضع النواة الصافية بدون initramfs)
if [ -n "${INITRAMFS_PATH:-}" ] && [ -f "$INITRAMFS_PATH" ]; then
    mcopy -i "$DISK_IMG" "$INITRAMFS_PATH" ::/initramfs.img
    echo "   📦 Initramfs copied: $INITRAMFS_PATH"
else
    echo "   🧼 Kernel-only mode (no external initramfs.img)"
fi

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
# ABI self-test (يتفعّل عند --abi-test — مستقل 100% داخل qet4/tests/)
# ══════════════════════════════════════════════════════════════════════════

if [[ "${1:-}" == "--abi-test" ]]; then
    ABI_BUILD_DIR="$KERNEL_DIR/target/${KERNEL_TARGET}-abi/debug"
    mkdir -p "$ABI_BUILD_DIR"

    echo ""
    echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
    echo "🔬 ABI Self-Test Build"
    echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"

    echo "🔨 [A0] Building standalone test binaries (abi_init, spin, exit_test)..."
    (cd "$ABI_INIT_DIR"  && $CARGO build --release -Z json-target-spec)
    (cd "$SPIN_DIR"      && $CARGO build --release -Z json-target-spec)
    (cd "$EXIT_TEST_DIR" && $CARGO build --release -Z json-target-spec)

    ABI_KER_TARGET_DIR="$KERNEL_DIR/target/abi_build"
    ABI_KER_OUT="$ABI_KER_TARGET_DIR/$KERNEL_TARGET/debug"
    ABI_BOOT_TARGET_DIR="$KERNEL_DIR/bootloader/target_abi"
    ABI_EFI_FILE="$ABI_BOOT_TARGET_DIR/$BOOT_TARGET/debug/qet4-bootloader.efi"

    echo "🔨 [C] kernel + abi-test-input..."
    cd "$KERNEL_DIR"
    $CARGO build --target-dir "$ABI_KER_TARGET_DIR" -Z json-target-spec --features abi-test-input

    echo "🔧 [D] Assembly (ABI stub)..."
    nasm -f elf64 boot/x86_64/syscall_entry.asm  -o "$ABI_KER_OUT/syscall_entry.o"
    nasm -f elf64 boot/x86_64/context_switch.asm -o "$ABI_KER_OUT/context_switch.o"

    echo "🔗 [E] Linking abi-test binary..."
    ABI_ELF="$ABI_BUILD_DIR/qet4_abitest.elf"
    ld.lld-19 \
        -T boot/linker.ld \
        --pie \
        "$ABI_KER_OUT/syscall_entry.o" \
        "$ABI_KER_OUT/context_switch.o" \
        "$ABI_KER_OUT/libqet4.a" \
        -o "$ABI_ELF"

    echo "🔨 [F] بناء UEFI Bootloader + initramfs (ABI test)..."
    ABI_SHA256="$(sha256sum "$ABI_ELF" | awk '{print $1}')"
    openssl pkeyutl -sign -inkey "$ED25519_KEY" -rawin -in "$ABI_ELF" -out "$ABI_BUILD_DIR/qet4.sig"
    ABI_INITRD="$ABI_BUILD_DIR/initramfs.img"
    python3 "$SCRIPT_DIR/pack_initramfs.py" --out "$ABI_INITRD" \
        "init=$ABI_INIT_DIR/target/x86_64-qet4-user/release/abi_init" \
        "spin=$SPIN_DIR/target/x86_64-qet4-user/release/spin" \
        "exit_test=$EXIT_TEST_DIR/target/x86_64-qet4-user/release/exit_test"

    cd "$KERNEL_DIR/bootloader"
    QET4_KERNEL_SHA256="$ABI_SHA256" QET4_ED25519_PUBKEY="$QET4_ED25519_PUBKEY" $CARGO build \
        --target-dir "$ABI_BOOT_TARGET_DIR" \
        --target x86_64-unknown-uefi \
        -Z build-std=core,compiler_builtins \
        -Z build-std-features=compiler-builtins-mem

    echo "💿 [G] Building abi-test disk image..."
    ABI_DISK="$ABI_BUILD_DIR/qet4-abitest.img"
    dd if=/dev/zero of="$ABI_DISK" bs=1M count=64 status=none
    mformat -i "$ABI_DISK" -F -v "QET4ABI" ::
    mmd  -i "$ABI_DISK" ::/EFI          2>/dev/null || true
    mmd  -i "$ABI_DISK" ::/EFI/BOOT     2>/dev/null || true
    mcopy -i "$ABI_DISK" "$ABI_EFI_FILE"          ::/EFI/BOOT/BOOTX64.EFI
    mcopy -i "$ABI_DISK" "$ABI_ELF"              ::/qet4.elf
    mcopy -i "$ABI_DISK" "$ABI_BUILD_DIR/qet4.sig" ::/qet4.sig
    mcopy -i "$ABI_DISK" "$ABI_INITRD"           ::/initramfs.img
    mcopy -i "$ABI_DISK" /tmp/startup.nsh        ::/startup.nsh

    echo ""
    echo "🚀 [H] Running QEMU ABI test..."
    LOG="$(mktemp)"
    KVM_FLAGS=""
    if [ -w /dev/kvm ]; then
        KVM_FLAGS="-enable-kvm -cpu host -smp 2"
    fi
    qemu-system-x86_64 \
        $KVM_FLAGS \
        -bios "$OVMF_PATH" \
        -drive format=raw,file="$ABI_DISK",if=none,id=esp \
        -device ahci,id=ahci \
        -device ide-hd,drive=esp,bus=ahci.0 \
        -display none \
        -monitor none \
        -serial "file:$LOG" \
        -no-reboot \
        -m 256M &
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

    kill -9 "$QEMU_PID" 2>/dev/null || true
    wait "$QEMU_PID" 2>/dev/null || true
    if [ "$RESULT" != "PASS" ]; then
        tail -n 30 "$LOG" 2>/dev/null || true
    fi
    rm -f "$LOG"

    echo ""
    case "$RESULT" in
        PASS)    echo "✅ ABI self-test PASSED" ;;
        FAIL)    echo "❌ ABI self-test FAILED"; exit 1 ;;
        TIMEOUT) echo "⚠️  ABI self-test INCONCLUSIVE (timeout ${TIMEOUT}s)"; exit 1 ;;
        QEMU_EXITED) echo "⚠️  QEMU exited prematurely"; exit 1 ;;
    esac
fi
