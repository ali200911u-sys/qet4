---
id: milestone-18
number: "18"
title: "المرحلة 18: بناء محمل الإقلاع UEFI Bootloader النقي من الصفر بـ Rust"
date: "2026-10-23"
time: "11:37 PM"
timezone: "GMT+3"
tag: "boot"
tag_label: "محمل الإقلاع (UEFI)"
summary: "بناء بوتلودر UEFI كامل من الصفر بلغة Rust نقية (no_std) بدون أي crate خارجي، يتعامل مع UEFI Services ويستخرج بروتوكول الرسوميات GOP ويحمل نوى ELF64."
---

# 🏆 Milestone — UEFI Bootloader من الصفر

**تاريخ البداية:** 2026-10-23 | **الوقت:** 23:37 (بتوقيت الرياض)

---

## ما تم إنجازه

---
### 2. بناء UEFI Bootloader من الصفر بـ Rust (بلا أي crate خارجي)

أنشأت `bootloader/` crate كامل من الصفر يعمل على `x86_64-unknown-uefi`:

- **`uefi_types.rs`** — تعريف كامل لـ UEFI FFI بالـ raw pointers: `EfiSystemTable`, `EfiBootServices`, `EfiGop`, `EfiSimpleFileSystem`، كل ذلك بدون أي مكتبة خارجية.
- **`elf.rs`** — محمّل ELF64 يقرأ program headers ويُخصص الذاكرة الفيزيائية بـ `AllocateAddress` ويُنسخ الـ segments إلى مكانها الصحيح عند 1MB.
- **`gop.rs`** — يقرأ `GraphicsOutputProtocol` ويستخرج `phys_base`, `width`, `height`, `pixels_per_scan_line`, `pixel_format`.
- **`mmap.rs`** — يحوّل `EFI MemoryMap` إلى `MemoryRegion[]` مفهومة للكرنل مع تصنيف كل منطقة (Free / Reserved / ACPI...).
- **`boot_info.rs`** — تعريف `BootInfo` متوافق تماماً مع `kernel/hal/boot.rs` بنفس الـ `repr(C)`.
- **`main.rs`** — تسلسل الإقلاع الكامل: GOP → RSDP → ELF → MemoryMap → ExitBootServices → jump to kernel.

---

### 3. تعديل نقطة الدخول الكرنل لاستقبال UEFI

أنشأت `kernel_main_uefi` في `kernel/arch/x86_64/boot.rs` بديلاً عن `boot_entry_x86` القديم الذي كان يحلل Multiboot2. الجديد يستقبل `*const BootInfo` مباشرة في `rdi`.

حدّثت `boot/linker.ld` ليكون `ENTRY(kernel_main_uefi)` وأزلت كل أقسام Multiboot.

---

### 4. إعادة كتابة سكربتات البناء والتشغيل

أعدت كتابة `tools/build.sh` و `tools/run.sh` بالكامل:
- البناء ينتج `disk.img` (64MB FAT32 ESP) عبر `mtools` بدلاً من `grub-mkrescue`.
- التشغيل يستخدم OVMF عبر AHCI drive بدلاً من CDROM.

---

### 5. تصيد وحل ثلاثة أخطاء معمارية نادرة

كل خطأ من هذه اكتُشف بالتحليل الدقيق وليس بالتخمين:

**الخطأ الأول — `#UD` Invalid Opcode:**
UEFI يُفعّل SSE لنفسه لكن لا يضمن بقاء `CR4.OSFXSR` بعد `ExitBootServices`. أضفنا تفعيل SSE صريحاً بـ `btr`/`bts` في `kernel_main_uefi` (لأن `and rax, imm64` غير مدعوم في x86_64).

**الخطأ الثاني — ترتيب registers في naked function:**
اكتشفت من dump الـ registers أن `RDI = stack_top` و`RSI = boot_ptr` — مقلوبان! الـ Rust compiler يُعيّن registers الـ naked function بترتيب غير محدد. الحل: استبدلت الـ naked function بـ `inline asm` مع named registers صريحة (`entry`, `stk`, `boot`).

**الخطأ الثالث — Page Fault في `vmm.rs`:**
بعد نجاح الإقلاع ظهر `[PF] err=0x3 CR2=0xF801440`. التشخيص: UEFI page tables (CR3=0xF801000) مُعلَّمة كـ read-only، وعند محاولة `vmm.rs` الكتابة فيها لتعيين الـ Framebuffer انهار كل شيء. الحل: أضفت `setup_page_tables()` في `kernel_main_uefi` تُنشئ identity map جديدة بـ static buffers + 2MB huge pages قبل `kernel_main`.

---

### 6. الكرنل يعمل بالكامل عبر UEFI

النتيجة النهائية التي حققناها:

```
Qet4 UEFI Bootloader v0.1
[1/5] GOP: OK
[2/5] RSDP: found
[3/5] ELF: loaded OK
[4/5] Memory map
[5/5] ExitBootServices → kernel

QOS - Qet4 Kernel (Microkernel)
IDT: OK | PMM: OK | VMM: OK | Heap: OK
GDT: OK | TSS: OK | Syscall: OK | PIT: OK
Memory: 108 MB free

init (PID 1)           ✅
name_server (PID 2)    ✅
vfs_server (PID 3)     ✅
display_server (PID 4) ✅
input_server (PID 5)   ✅
demo_app (PID 6)       ✅
nvme_driver (PID 7)    ✅
```

---

### 7. تنظيف المشروع من GRUB بالكامل

- حُذفت 3 ملفات ASM: `multiboot_header.asm`, `start.asm`, `long_mode_start.asm`.
- حُدِّث `README.md` و `KERNEL_ARCHITECTURE.md` وكل سكربتات البناء.
- كل إشارة لـ GRUB أو Multiboot2 في الكود والتوثيق استُبدلت بمعادلها UEFI.
- المشروع أصبح نقياً — GRUB2 غير موجود في أي مكان.

---

## الملفات المُنشأة

```
bootloader/
├── Cargo.toml
├── .cargo/config.toml
└── src/
    ├── main.rs
    ├── uefi_types.rs
    ├── boot_info.rs
    ├── elf.rs
    ├── gop.rs
    └── mmap.rs
```

## الملفات المُعدَّلة

```
kernel/arch/x86_64/boot.rs   ← kernel_main_uefi + setup_page_tables
kernel/hal/boot.rs            ← BootloaderKind + _pad
kernel/mm/mod.rs              ← تعليقات UEFI
kernel/arch/x86_64/acpi.rs   ← تعليقات UEFI
boot/linker.ld                ← ENTRY=kernel_main_uefi
tools/build.sh                ← mtools + UEFI pipeline
tools/run.sh                  ← OVMF + AHCI
README.md                     ← متطلبات UEFI
KERNEL_ARCHITECTURE.md        ← Boot Sequence + File Map + Build
```

## الملفات المحذوفة

```
boot/x86_64/multiboot_header.asm
boot/x86_64/start.asm
boot/x86_64/long_mode_start.asm
```

---

## التوثيق الرسمي والتحقق (إضافة لاحقة)

أُنشئ `bootloader/proofs/` كمجلد مخصص للتحقق الرسمي يحتوي:

**وثائق المواصفة:**
- `SPEC_FSM.md` — آلة الحالات M=(S,Σ,δ,S₀,Sfinal) مع إثبات حتمية الانتقالات وانتهاء الحلقات رياضياً.
- `SPEC_INVARIANTS.md` — لا-متغيرات عدم التداخل بين مناطق الذاكرة، محاذاة الصفحات والمكدس، عقود الدوال {P}/{Q} لكل ملف.

**كود الإثبات (Kani Harnesses) — 13 إثباتاً:**
- `verify_elf.rs` — 4 إثباتات: عدم القراءة خارج الملف، تصفير BSS، انتهاء الحلقة، صحة Magic.
- `verify_mmap.rs` — 4 إثباتات: عدم تجاوز MMAP_BUFFER، لا Integer Overflow، انتهاء الحلقة، اكتمال التصنيف.
- `verify_gop.rs` — 5 إثباتات: لا overflow في pitch×height، عدد الصفحات محدود، المحاذاة، لا تداخل مع الكرنل، صحة عنوان virt.
