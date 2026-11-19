# Qet4 Kernel — الدليل المعماري الشامل
# (AI Context Document — اقرأ هذا أولاً قبل أي ملف آخر)

> **الغرض:** هذا الملف يحتوي كل المعلومات المعمارية عن نواة Qet4.
> أي ذكاء اصطناعي يقرأه يستطيع فهم المشروع بالكامل بدون قراءة كل ملف مصدري.
> آخر تحديث: 2026-11-19 (Phase 37 / التحصين الشامل لـ 194 معضلة + 14 حزمة نقية + 166 اختبار وحدة)

---

## 1. ما هو Qet4؟

Qet4 (اسمه الكامل QOS / Qet4 Microkernel) هو **نظام تشغيل Microkernel فائق الصغر والأمان** مكتوب بـ **Rust + x86_64 Assembly**
يعمل على QEMU (x86_64)، يستخدم **UEFI Bootloader** مكتوب بـ Rust (بديل GRUB2) عبر OVMF.

### الفلسفة المعمارية
- **Microkernel حقيقي:** النواة تقدم فقط في Ring 0: إدارة الذاكرة، الجدولة وتعدد الأنوية (SMP)، أمان القدرات (CSpace)، ونظام IPC.
- **خدمات في Userspace:** كافة تعريفات العتاد (NVMe, Display, Input) والخوادم (VFS, Name Server, Init) تعمل كعمليات Ring 3 منفصلة.
- **لا مكتبة قياسية:** `#![no_std]` + `#![no_main]` — كل شيء مبني من الصفر.
- **صفر متغيرات عامة عشوائية (Zero Global Statics):** 14 حزمة نقية مستقلة بلا حالة عامة غير منضبطة.
- **التحقق الرسمي واختبارات الوحدة:** 166 اختبار وحدة مؤتمت بنسبة نجاح 100%، و89 برهاناً رياضياً بـ Kani، وتحصين 194 معضلة معمارية وأمنية.
- **رخصة خاصة:** مرخص بموجب رخصة خاصة (Custom License) تحمي الملكية الفكرية.

---

## 2. خريطة الملفات والحزم الـ 14 (File Map)

```
qet4/
├── Cargo.toml                  # تعريف الحزمة الرئيسية — staticlib (qet4)
├── Cargo.lock                  # أقفال الاعتماديات
├── Makefile                    # build → tools/build.sh, run → tools/run.sh
├── rust-toolchain.toml         # nightly-2026-08-01 + rust-src + llvm-tools
├── LICENSE                     # برخصة خاصة (Custom License)
├── README.md                   # دليل المشروع الشامل
├── KERNEL_ARCHITECTURE.md      # ← أنت هنا!
├── REVIEW_ISSUES.md            # مراجعة وتوثيق المعضلات المعمارية
├── MILESTONE_VULNERABILITIES_P1_P194.md # جدول حصر الـ 194 معضلة وإصلاحاتها
├── x86_64-qet4.json            # مواصفة الهدف للنواة (staticlib, no-redzone)
├── x86_64-qet4-user.json       # مواصفة الهدف لبرامج المستخدم (large code-model)
│
├── boot/                       # ملفات الإقلاع بـ Assembly ومخطط الربط
│   ├── linker.ld               # سكربت الربط: الكرنل يُحمَّل عند 1MB (UEFI)
│   ├── user.ld                 # سكربت ربط برامج المستخدم
│   └── x86_64/
│       ├── syscall_entry.asm   # نقطة دخول syscall (Ring3→Ring0)
│       └── context_switch.asm  # تبديل السياق بين العمليات + FXSAVE/FXRSTOR
│
├── bootloader/                 # محمل إقلاع UEFI 64-bit مكتوب بـ Rust
│   ├── Cargo.toml              # crate: qet4-bootloader (target: x86_64-unknown-uefi)
│   ├── proofs/                 # إثباتات Kani للبوتلودر (23 برهاناً رسمياً)
│   └── src/
│       ├── main.rs             # efi_main → ExitBootServices → jump to kernel
│       ├── boot_info.rs        # BootInfo struct (ABI-compatible with kernel)
│       ├── elf.rs              # ELF64 loader: يُحمّل qet4.elf @ 0x100000
│       ├── gop.rs              # GOP Framebuffer: phys_base + dimensions
│       └── mmap.rs             # EFI MemoryMap → MemoryRegion[]
│
├── abi/                        # [حزمة 1/14] العقد الثابت، تخطيط الذاكرة وBootInfo
│   └── src/ {lib.rs, boot.rs, layout.rs}
├── pmm/                        # [حزمة 2/14] مدير الذاكرة الفيزيائية النقي (Bitmap Allocator)
│   └── src/lib.rs              # 13 اختبار وحدة + إثباتات Kani
├── heap/                       # [حزمة 3/14] مخصص الذاكرة الديناميكية (Kernel Heap)
│   └── src/lib.rs              # 13 اختبار وحدة + إثباتات Kani
├── vmm/                        # [حزمة 4/14] مدير الذاكرة الافتراضية رباعية المستويات
│   └── src/ {lib.rs, table.rs, entry.rs, space.rs, addr.rs} # 16 اختبار وحدة
├── sched/                      # [حزمة 5/14] مجدول العمليات وتعدد الأنوية وحالات المهام
│   └── src/ {lib.rs, table.rs, context.rs, policy.rs, state.rs} # 15 اختبار وحدة
├── cap/                        # [حزمة 6/14] محرك سجن القدرات وفضاء الصلاحيات CSpace
│   └── src/ {lib.rs, cspace.rs, types.rs} # 13 اختبار وحدة
├── ipc/                        # [حزمة 7/14] طوابير بريد الاتصال البيني السريع
│   └── src/ {lib.rs, mailbox.rs, port.rs, message.rs} # 13 اختبار وحدة
├── elf/                        # [حزمة 8/14] مفسر وفاحص ملفات ELF64
│   └── src/ {lib.rs, parser.rs, header.rs, segment.rs} # 14 اختبار وحدة
├── syscall/                    # [حزمة 9/14] موجه نداءات النظام وفحص البفرات
│   └── src/ {lib.rs, router.rs, sanitize.rs, numbers.rs, gate.rs} # 16 اختبار وحدة
├── irq/                        # [حزمة 10/14] جدول مقاطعات العتاد النقي
│   └── src/ {lib.rs, table.rs, entry.rs} # 13 اختبار وحدة
├── sync/                       # [حزمة 11/14] أقفال التزامن الآمنة SpinlockIrq
│   └── src/ {lib.rs, spinlock.rs, guard.rs, cpu.rs} # 13 اختبار وحدة
├── arch/                       # [حزمة 12/14] تجريد معمارية x86_64
│   └── src/ {lib.rs, gdt.rs, idt.rs, tss.rs} # 13 اختبار وحدة
├── console/                    # [حزمة 13/14] واجهات الإخراج والتسجيل (Serial + PSF Font)
│   └── src/ {lib.rs, framebuffer.rs, serial.rs, terminal.rs, font.rs, draw.rs} # 14 اختبار وحدة
│
├── core/                       # [حزمة 14/14] قلب النواة ومنسق الإقلاع الشامل
│   └── src/
│       ├── lib.rs              # نقطة الربط العليا وkernel_main
│       ├── services.rs         # إطلاق خدمات مساحة المستخدم (init, vfs, disp, ...)
│       ├── arch/               # برامج العتاد المباشرة (apic, acpi, ioapic, smp, pit)
│       ├── mm/                 # غلاف PMM و VMM و Heap
│       ├── sched/              # مجدول العمليات الميداني
│       ├── ipc/                # معالجة رسائل النواة
│       ├── cap/                # غلاف CSpace
│       ├── irq/                # معالجة ومقاطعات IO-APIC
│       └── syscall/            # توزيع نداءات النظام
│
├── libs/                       # مكتبات عتاد داخلية vendored لبيئة no_std
├── tools/                      # سكربتات البناء والتشغيل والتحقق (build.sh, run.sh)
├── tests/                      # اختبارات الـ spin companion وABI
└── website/                    # منصة التوثيق المستقلة (Single-file SSG dist/index.html)
```

---

## 3. تسلسل الإقلاع (Boot Sequence) — UEFI

### المرحلة 1: UEFI Bootloader (bootloader/src/main.rs)

```
OVMF → BOOTX64.EFI (efi_main)
  ├─ [1] تهيئة GOP Framebuffer → phys_base + أبعاد + bpp
  ├─ [2] البحث عن ACPI RSDP في EFI Configuration Table
  ├─ [3] تحميل qet4.elf من ESP:
  │   ├─ locate Simple File System Protocol
  │   ├─ open root directory → qet4.elf
  │   ├─ قراءة ELF header + program headers
  │   ├─ AllocateAddress @ paddr لكل PT_LOAD segment
  │   └─ نسخ بيانات الـ segments → physical memory
  ├─ [4] GetMemoryMap → تخزين في MMAP_BUFFER static
  ├─ [5] ExitBootServices (آخر نقطة يعمل فيها UEFI)
  ├─ [6] cli — PIT timer لا يزال يعمل من PIC!
  ├─ [7] fill_boot_info: EFI MemoryMap → BootInfo.memory_regions[]
  └─ [8] inline asm jump:
      cli
      mov rsp, stack_top   # مكدس النواة (static 64KB)
      and rsp, -16         # محاذاة 16-byte
      mov rdi, boot_ptr    # أول argument (BootInfo*)
      xor rbp, rbp
      jmp entry_point      # kernel_main_uefi
```

### المرحلة 2: Rust — kernel_main_uefi (kernel/arch/x86_64/boot.rs)

```
kernel_main_uefi(boot_ptr: *const BootInfo):
  ├─ [0] تفعيل SSE:
  │   ├─ btr CR0, 2   # clear CR0.EM
  │   ├─ bts CR0, 1   # set  CR0.MP
  │   ├─ bts CR4, 9   # set  CR4.OSFXSR
  │   └─ bts CR4, 10  # set  CR4.OSXMMEXCPT
  ├─ [1] setup_page_tables() — يُنشئ identity map جديداً:
  │   ├─ PD_ID0:  0x0000_0000 → 0x4000_0000 (1GB, 2MB pages, RW)
  │   ├─ PD_USER: 0x8000_0000 → 0xC000_0000 (user space, RW)
  │   ├─ PD_FB:   0xE000_0000 → 0xF000_0000 (framebuffer, PWT|PCD)
  │   ├─ PD_HEAP: 0x4444_4444_0000 (kernel heap)
  │   └─ mov cr3, PML4  # تحميل الجداول الجديدة
  └─ kernel_main(boot)  # → المرحلة 3
```

### المرحلة 3: Rust — kernel_main (kernel/core/lib.rs)

```
kernel_main(boot: &'static BootInfo):
  ┌─── تهيئة مبكرة ───────────────────────────────────────────
  │ 1. arch::current::early_init()     — COM1 Serial فقط (115200, 8N1)
  │    ⚡ يسمح بـ serial_log!() من أول سطر
  │ 2. EarlyConsole::clear()           — مسح شاشة التسلسلي (GOP-based)
  │ 3. interrupts::init()              — تحميل IDT (exceptions + timer)
  │ 4. mm::init(boot)                  — PMM bitmap من BootInfo.memory_regions
  │    ├─ تصفير bitmap (كل شيء محجوز)
  │    ├─ معالجة BootInfo.regions[] (MemoryKind::Free → mark_free)
  │    ├─ حجز 0-1MB (بيوس) و 1-4MB (كرنل)
  │    └─ apply_framebuffer_map() → ربط FB بـ 0xE0000000 (PTE_PCD)
  │ 5. mm::heap::init_heap()           — كومة 256KB @ 0x4444_4444_0000
  │    └─ 64 صفحة: alloc_frame + map_page + init linked-list
  │
  ├─── Framebuffer Console ────────────────────────────────────
  │ 6. لو FB متاح:
  │    ├─ FbConsole::new(fb)
  │    ├─ clear() بلون navy-black (0x0A, 0x0E, 0x1A)
  │    ├─ طباعة شريط علوي (cyan) + أبعاد FB + رسالة ترحيب
  │    └─ serial_log!() بمعلومات FB
  │
  ├─── تهيئة الأجهزة ─────────────────────────────────────────
  │ 7. arch::current::init(init_kstack_top):
  │    ├─ gdt::init()    — GDT جديد (7 entries) + TSS (IST1/2/3)
  │    │   ├─ إعادة تحميل CS عبر far retfq
  │    │   ├─ DS/ES/SS = KERNEL_DS, FS/GS = 0
  │    │   └─ ltr TSS_SEL
  │    ├─ pic::init()    — remap PIC: IRQ0→0x20, IRQ0 فقط مُفعّل
  │    ├─ pit::init()    — Channel 0, Mode 3, ~100Hz (divisor=11931)
  │    ├─ percpu::init() — IA32_KERNEL_GS_BASE = &PER_CPU, GS_BASE = 0
  │    ├─ swapgs         — 🔴 تبديل GS لوضع النواة (GS_BASE = percpu)
  │    └─ syscall::init()— EFER.SCE=1, EFER.NXE=1, STAR, LSTAR, SFMASK
  │ 8. sched::init()                   — kernel_main = idle task (PID 0)
  │
  ├─── تفعيل المقاطعات + طباعة حالة ──────────────────────────
  │ 9. طباعة حالة النظام على VGA text (IDT/PMM/VMM/Heap/GDT/TSS...)
  │10. arch::irq_enable()              — sti (🔴 Timer IRQ يبدأ الآن!)
  │
  ├─── إطلاق الخدمات ─────────────────────────────────────────
  │11. spawn init (PID 1)              — من ELF مدمج (include_bytes!)
  │    └─ kernel_grant_port_pair لا يُستدعى هنا (init هو الجذر)
  │12. spawn vfs_server (PID 2)        — + kernel_grant_port_pair(init, vfs)
  │13. spawn display_server (PID 3)    — + kernel_grant_port_pair(init, disp)
  │14. spawn input_server (PID 4):
  │    ├─ cli → INPUT_SERVER_PID.store(pid) → sti
  │    │  ⚠️ cli/sti يمنع Timer من جدولة input قبل تسجيل PID
  │    └─ kernel_grant_port_pair(init, input)
  │    └─ [abi-test فقط] spawn spin companion (PID 6)
  │15. cli → spawn demo_app (PID 5):
  │    ├─ kernel_grant_port_pair(init, demo)
  │    ├─ kernel_grant_port_pair(demo, display) — قناة مباشرة
  │    └─ sti
  │
  └─── Idle Loop ──────────────────────────────────────────────
  16. loop { hlt }                     — ينتظر Timer IRQ
```

---

## 4. خريطة الذاكرة (Memory Layout)

### الذاكرة الفيزيائية
```
0x0000_0000 — 0x000F_FFFF  (1MB)    محجوز للـ BIOS
0x0010_0000 — 0x003F_FFFF  (3MB)    الكرنل نفسه (يُحمّل عند 1MB)
0x0040_0000 — 0x07FF_FFFF  (124MB)  ذاكرة حرة (PMM bitmap)
```

### الذاكرة الافتراضية
```
 العنوان الافتراضي            الحجم      الاستخدام
───────────────────────────────────────────────────────────────
0x0000_0000 — 0x3FFF_FFFF   (1GB)    Identity Map: PDP[0] (صفحات 2MB ضخمة)
0x4000_0000 — 0x7FFF_FFFF   (1GB)    Identity Map: PDP[1] (صفحات 2MB ضخمة)
                                      ↑ الكيرنل يعمل هنا (أول 2GB)

0x8000_0000 — 0x8FFF_FFFF   (256MB)  USER_CODE_BASE
                                      كل slot يأخذ 0x10000 (64KB)
                                      العنوان = 0x8000_0000 + slot * 0x10000

0x9000_0000 — 0x9FFF_FFFF   (256MB)  USER_STACK_BASE
                                      كل slot يأخذ 0x10000 (64KB)
                                      RSP يبدأ من أعلى الصفحة - 8

0xA000_0000 — 0xAFFF_FFFF   (256MB)  KERNEL_STACKS_BASE
                                      كل slot = 8KB (صفحتين) + 4KB guard page
                                      العنوان = 0xA000_0000 + slot * 12KB

0xC000_0000                          USER_SPACE_END — حد مساحة المستخدم
                                      validate_user_buffer يرفض أي عنوان ≥ هنا

0xE000_0000                          FB_VIRT_BASE — Framebuffer المربوط
                                      في PDP[3] (3-4GB)

0x4444_4444_0000                     HEAP_START — كومة النواة (256KB = 64 صفحة)
                                      بعيدة عن Identity Map لمنع التصادم
```

### ⚠️ حدود الأمان
- `validate_user_buffer(ptr, len)`:
  - يقبل عناوين بين `0x8000_0000` و `0xC000_0000` فقط
  - يفحص overflow: `ptr.checked_add(len)` → None = محاولة اختراق
  - `len == 0` → `true` (عملية فارغة مقبولة)
- أي عنوان نواة من Ring 3 → يُرفض فوراً
- أي مؤشر syscall يمر عبر هذا الفحص **قبل أي قراءة/كتابة**

---

## 5. GDT + Segments

```
Index  Selector  الوصف          DPL   Encoding                         ملاحظات
─────  ────────  ─────────────  ───   ────────────────────────────────  ──────────────
0      0x00      Null           -     0x0000000000000000
1      0x08      Kernel Code    0     0x00AF_9A00_0000_FFFF            Long mode (L=1, D=0)
2      0x10      Kernel Data    0     0x00CF_9200_0000_FFFF
3      0x18      User Data      3     0x00CF_F200_0000_FFFF            ⚠️ قبل User Code!
4      0x20      User Code      3     0x00AF_FA00_0000_FFFF            Long mode (L=1, D=0)
5-6    0x28      TSS            0     128-bit descriptor (2 entries)
```

**سبب ترتيب User Data قبل User Code:**
`sysret` يحسب: `SS = STAR[63:48] + 8`, `CS = STAR[63:48] + 16`
لذا `STAR[63:48] = 0x10` → `SS = 0x18 (User Data)`, `CS = 0x20 (User Code)` ✅

**Selectors المستخدمة في الكود:**
```rust
KERNEL_CS = 0x08        // syscall_entry.asm, far retfq
KERNEL_DS = 0x10        // DS/ES/SS بعد GDT reload
USER_DS   = 0x18 | 3    // = 0x1B — iretq SS في user_trampoline
USER_CS   = 0x20 | 3    // = 0x23 — iretq CS في user_trampoline
TSS_SEL   = 0x28        // ltr
```

### TSS (Task State Segment)
```
حقل         القيمة                   الاستخدام
──────────  ──────────────────────   ────────────────────────
rsp0        يُحدّث كل context switch  مكدس النواة عند Ring3→Ring0
IST1        DOUBLE_FAULT_STACK top   8KB — مكدس Double Fault (#DF)
IST2        NMI_STACK top            8KB — مكدس NMI (paranoid swapgs)
IST3        MC_STACK top             8KB — مكدس Machine Check (#MC)
iopb_offset sizeof(Tss)              لا I/O port bitmap
```

---

## 6. نظام المقاطعات (Interrupts)

### PIC Remap (8259)
```
Master PIC: IRQ 0-7  → vectors 0x20-0x27
Slave PIC:  IRQ 8-15 → vectors 0x28-0x2F
مُفعّل: IRQ0 (Timer) فقط — mask = 0xFE (master), 0xFF (slave)
```

### PIT Timer (8254)
- Channel 0, Mode 3 (square wave), divisor = 11931
- التردد = 1,193,182 / 11931 ≈ **100 Hz** (~10ms per tick)
- يُطلق vector 0x20 → `timer_entry_asm`

### IDT Handlers

| Vector | الخطأ | المعالج | IST | السلوك |
|--------|-------|---------|-----|--------|
| 3 | Breakpoint | `breakpoint_handler` | - | طباعة VGA |
| 8 | Double Fault | `double_fault_handler` | IST1 | halt loop |
| 2 | NMI | `nmi_handler` | IST2 | paranoid swapgs (RDMSR check) |
| 13 | GPF | `gpf_handler` | - | Ring3→قتل العملية, Ring0→halt |
| 14 | Page Fault | `page_fault_handler` | - | Ring3→قتل العملية, Ring0→halt |
| 0x20 | Timer | `timer_entry_asm` | - | swapgs-aware + tick + eoi |

### NMI Handler — Paranoid SwapGS

**المشكلة:** NMI يمكن أن يقع في نافذة حرجة بين `syscall` وأول `swapgs` — حيث CS=kernel لكن GS=user.

**الحل:**
```
1. RDMSR(IA32_GS_BASE = 0xC000_0101)  → قراءة GS.base الحالي
2. لو gs_base < 0xFFFF_8000_0000_0000 → user GS → نحتاج swapgs
3. لو gs_base ≥ 0xFFFF_8000_0000_0000 → kernel GS → لا swapgs
4. swapgs (لو محتاج) → جسم المعالج → swapgs (لو محتاج)
```

> ⚠️ حالياً المعالج لا يستخدم GS، لكن الكود جاهز لأي استخدام مستقبلي.

### Timer Entry (naked Rust function) — `timer_entry_asm`

**المشكلة:** Timer يمكن أن يأتي من Ring 0 أو Ring 3 → swapgs مشروط.

**الحل:** فحص `CS.RPL` من interrupt frame:
```
timer_entry_asm:
  push r12                        ; حفظ callee-saved (سيحمل RPL flag)
  push rax,rcx,rdx,rsi,rdi,r8-r11 ; caller-saved (10 pushes)
  
  mov rax, [rsp + 88]             ; CS من interrupt frame (80+8 bytes offset)
  and rax, 3                      ; استخراج RPL
  mov r12d, eax                   ; حفظ RPL في r12 (callee-saved!)
  jz 1f                           ; RPL=0 → من kernel → لا swapgs
  swapgs                          ; من ring 3 → swapgs
1:
  call tick                       ; sched::tick()
  call eoi                        ; pic::send_eoi(0)
  
  test r12d, r12d                 ; فحص RPL المحفوظ
  jz 2f
  swapgs                          ; استعادة user GS
2:
  pop r11..rax, r12               ; استعادة بالعكس
  iretq
```

**لماذا r12 وليس متغير عادي؟**
- `r12` هو callee-saved → محمي عبر `call tick` و `call eoi`
- أي register آخر (r8-r11, rax-rdx) قد يُفسد من الدوال المستدعاة

---

## 7. نظام Syscall / Sysret

### MSRs
```
MSR                   القيمة          الغرض
────────────────────  ────────────    ────────────────────────────────
EFER (0xC0000080)     SCE=1, NXE=1   تفعيل syscall + NX bit
STAR (0xC0000081)     [63:48]=0x10    sysret: SS=0x18, CS=0x20
                      [47:32]=0x08    syscall: CS=0x08, SS=0x10
LSTAR (0xC0000082)    syscall_entry   عنوان نقطة الدخول (ASM)
SFMASK (0xC0000084)   0x47700         إخفاء: IF|TF|DF|IOPL|NT|AC
```

### SFMASK — لماذا هذه الأعلام بالذات؟
| Flag | Bit | لماذا نخفيها |
|------|-----|-------------|
| IF | 9 | منع reentrancy أثناء تبديل المكدس |
| TF | 8 | منع single-step trap في kernel mode |
| DF | 10 | منع backward-memcpy (REP MOVSB direction) |
| IOPL | 12-13 | منع I/O privilege escalation |
| NT | 14 | منع nested task flag corruption |
| AC | 18 | منع alignment check exceptions |

### syscall_entry.asm — التدفق الكامل

```
   Ring 3 (userspace)                    Ring 0 (kernel)
   ──────────────────                    ──────────────────
   rax = syscall num
   rdi = arg1
   rsi = arg2
   rdx = arg3
   r10 = arg4
   ─── syscall ───────────────────────→
                                         1. swapgs
                                         2. [gs:8] = RSP (user RSP → percpu)
                                         3. RSP = [gs:0] (kernel RSP ← percpu)
                                         4. push: user_RSP, RCX(=RIP), R11(=RFLAGS)
                                                  rbp, rbx, r12-r15 (callee-saved)
                                                  rdi, rsi, rdx, r8-r10 (args)
                                                  = 15 pushes total
                                         5. arg translation:
                                            r8  ← r10  (a4)
                                            rcx ← rdx  (a3)
                                            rdx ← rsi  (a2)
                                            rsi ← rdi  (a1)
                                            rdi ← rax  (num)
                                         6. sub rsp, 8 (محاذاة 16-byte)
                                         7. call syscall_dispatch → rax = result
                                         8. add rsp, 8
                                         9. pop: r10..rdi, r15..rbp, R11, RCX, RSP
                                        10. swapgs
   ←─── o64 sysret ────────────────────
   rax = return value
```

### ⚠️ تخطيط Frame المكدس (15 pushes + sub 8 = 128 بايت)

```
Offset   المحتوى              ملاحظة
──────   ───────────────────   ─────────────────────
[rsp+0]  فراغ محاذاة (sub 8)   ← shallowest
[rsp+8]  r10 (arg4 أصلي)
[rsp+16] r9
[rsp+24] r8
[rsp+32] rdx (arg3 أصلي)
[rsp+40] rsi (arg2 أصلي)
[rsp+48] rdi (arg1 أصلي)
[rsp+56] r15
[rsp+64] r14
[rsp+72] r13
[rsp+80] r12
[rsp+88] rbx
[rsp+96] rbp
[rsp+104] r11 = user RFLAGS
[rsp+112] rcx = user RIP
[rsp+120] user RSP              ← deepest
```

### جدول Syscalls
```
Num  الاسم            المعاملات                           الوصف
───  ──────────────   ────────────────────────────────   ──────────────────────
0    SYS_EXIT         arg1=exit_code                     إنهاء العملية
1    SYS_WRITE        arg1=ptr, arg2=len                 طباعة على VGA text (حد 4KB)
2    SYS_SEND         arg1=port_index, arg2=msg_ptr,     إرسال رسالة IPC
                      arg3=msg_len                        ⚠️ يرجع MAX-2 لو الصندوق ممتلئ!
3    SYS_RECV         arg1=buf_ptr, arg2=buf_len          استقبال رسالة (blocking)
4    SYS_YIELD        -                                  تنازل عن CPU
5    SYS_SPAWN        arg1=elf_ptr, arg2=elf_len,        إطلاق عملية (PID 1 فقط!)
                      arg4=port_outptr                    يكتب port_index في *arg4
6    SYS_GET_SENDER   -                                  PID آخر مرسل (deprecated → RECV2)
7    SYS_DRAW         arg1=col, arg2=row, arg3=packed    رسم حرف VGA text
8    SYS_READ_KEY     -                                  scancode (input_server فقط!)
9    SYS_GET_FB_INFO  arg1=ptr (16 bytes out)            معلومات Framebuffer
10   SYS_DRAW_FB      arg1=src, arg2=dst_off, arg3=len   blit بكسلات → FB
11   SYS_DRAW_CHAR_FB arg1=packed(ch,x,y),               رسم حرف بخط النواة
                      arg2=fg_rgb, arg3=bg_rgb
12   SYS_FILL_FB_RECT arg1=packed(x,y),                  تعبئة مستطيل بلون
                      arg2=packed(w,h), arg3=rgb
13   SYS_RECV2        arg1=buf_ptr, arg2=buf_len          استقبال + reply_port
                                                           rax = (reply_port<<32) | copy_len
───  ──────────────── ABI Test فقط (feature-gated) ──── ──────────────────────
98   SYS_ARG_ECHO     arg1..arg4                          a1 ^ a2.rot(1) ^ a3.rot(2) ^ a4.rot(3)
99   SYS_GET_SWITCH   -                                   عداد yield context switches
```

### رموز الخطأ
```
القيمة              الرمز       الاستخدام
───────────────    ──────────  ────────────────────────
u64::MAX           ERROR       خطأ عام / عنوان غير صالح
u64::MAX - 1       EFAULT      عنوان مؤشر فاسد / لا صلاحية
u64::MAX - 2       EPERM       لا صلاحية (SYS_SPAWN) / صندوق ممتلئ (SYS_SEND)
0x100              NO_KEY      SYS_READ_KEY: لا بيانات حالياً
0                  OK          نجاح (SYS_WRITE, SYS_SEND, SYS_YIELD)
```

---

## 8. إدارة الذاكرة

### PMM (Physical Memory Manager) — `kernel/mm/mod.rs`
- **خوارزمية:** Bitmap Allocator
- **حجم:** 32768 صفحة = 128MB max (512 entries × 64 bits)
- **عمليات ذرية:** `AtomicU64` مع `fetch_or` / `fetch_and`
- **`alloc_frame()`:** يبحث عن أول bit=0 (`trailing_ones`)، يحجزه بـ CAS (`fetch_or`)
  - لو `fetch_or` يُعيد bit=1 → race condition → يتابع البحث
- **`dealloc_frame()`:** يفحص `is_used` أولاً → `mark_free` + عداد
- **التهيئة:** يقرأ memory_regions من BootInfo (مجمّعة من UEFI EFI Memory Map)
  - يحجز كل شيء أولاً (`u64::MAX`)
  - يحرر فقط المناطق `entry_type == 1` (Available RAM)
  - يحجز أول 1MB (BIOS) و 1-4MB (كرنل)

### VMM (Virtual Memory Manager) — `kernel/mm/vmm.rs`
- **4-Level Paging:** PML4 → PDP → PD → PT → Physical Frame
- **Identity Map:** أول 2GB بصفحات 2MB ضخمة (من start.asm)

#### الدوال الرئيسية
| الدالة | الوصف |
|--------|-------|
| `map_page(virt, phys, flags)` | ربط في CR3 الحالي (boot) |
| `map_page_in(pml4, virt, phys, flags)` | ربط في جدول صفحات محدد |
| `unmap_page(virt)` | إزالة ربط + `invlpg` (TLB flush) |
| `get_mapped_phys(pml4, virt)` | جلب العنوان الفيزيائي المربوط |
| `update_page_flags_in(pml4, virt, flags)` | دمج صلاحيات (NX removal, W addition) |
| `create_user_address_space()` | إنشاء PML4 جديد لعملية |
| `validate_user_buffer(ptr, len)` | فحص أمان مؤشر Ring 3 |

#### `create_user_address_space()` — التفاصيل
```
1. تخصيص PML4 جديد + تصفير
2. قراءة PDP من boot PML4[0]
3. تخصيص PDP جديد + تصفير
4. نسخ PDP[0] (0-1GB) → kernel identity map
5. نسخ PDP[1] (1-2GB) → kernel identity map
6. نسخ PDP[3] (3-4GB) → FB عند 0xE0000000
   ⚠️ PDP[2] تُترك فارغة — user stack يُربط لاحقاً
7. كتابة PDP الجديد في PML4[0] مع PTE_USER
```

#### `ensure_table()` — إنشاء جداول وسيطة
```
لو entry.Present:
  - فحص flags ناقصة → إضافتها (مثل PTE_USER)
  - إرجاع العنوان الموجود
لو !entry.Present:
  - alloc_frame() → تصفير → كتابة entry
  - إرجاع العنوان الجديد
```

#### أعلام PTE (x86_64)
```
Bit   الاسم          القيمة        الاستخدام
───   ──────────     ──────        ─────────────────────────
0     PTE_PRESENT    1 << 0        الصفحة موجودة
1     PTE_WRITABLE   1 << 1        قابلة للكتابة
2     PTE_USER       1 << 2        وصول Ring 3
4     PTE_PCD        1 << 4        Cache Disable (ضروري لـ FB مع KVM)
7     PTE_HUGE       1 << 7        صفحة 2MB ضخمة
63    PTE_NO_EXEC    1 << 63       ممنوع التنفيذ (يتطلب EFER.NXE=1)
```

### ⚠️ القاعدة الذهبية: تصفير الجداول
أي إطار يُخصص لجدول صفحات **يجب تصفيره** فوراً (`zero_frame()`) قبل الاستخدام.
بدون ذلك، entries قديمة قد تحتوي Present=1 → corruption صامت.

### Heap — `kernel/mm/heap.rs`
- **خوارزمية:** Linked-List Free-List مع Coalescing
- **بداية:** `0x4444_4444_0000`
- **حجم أولي:** 256KB (64 صفحة)
- **`GlobalAlloc`:** محمي بـ `spin::Mutex` + `cli/sti` (منع reentrancy)

#### هيكل FreeNode
```
+------------------+
| size: usize      |  ← حجم الكتلة الكامل (header + data)
| next: *mut Node  |  ← الكتلة الحرة التالية (null = آخر)
+------------------+
| ... مساحة حرة .. |
+------------------+
```

#### خوارزمية التخصيص (alloc_inner)
```
1. حساب الحجم المطلوب: max(size, MIN_BLOCK_SIZE)
2. المشي في القائمة المترابطة
3. لكل كتلة: حساب padding للمحاذاة
4. لو الكتلة كافية:
   a. remaining ≥ MIN_BLOCK_SIZE → تقسيم: باقي يصبح كتلة حرة
   b. remaining < MIN_BLOCK_SIZE → الكتلة كلها تُستهلك
5. كتابة الحجم في header (للـ dealloc)
6. إرجاع المؤشر بعد الـ header
```

#### خوارزمية التحرير (dealloc_inner) — مع Coalescing
```
1. قراءة حجم الكتلة من header
2. إدراج الكتلة في القائمة مرتبة حسب العنوان
3. محاولة الدمج مع الكتلة التالية:
   - لو new_node_end == next → دمج
4. محاولة الدمج مع الكتلة السابقة:
   - لو prev_end == new_node → دمج
```

#### الحماية من المقاطعات
```
alloc():
  cli → lock mutex → alloc_inner → unlock → sti

dealloc():
  cli → lock mutex → dealloc_inner → unlock → sti
```

**لماذا cli/sti بالإضافة للـ Mutex؟**
لو Timer IRQ يقاطع أثناء ما المكدس الرئيسي يعدل القائمة المترابطة،
ومعالج المقاطعة حاول يخصص ذاكرة → deadlock (Mutex مقفول) أو corruption.

---

## 9. الجدولة (Scheduler)

### الخوارزمية: Round-Robin — `kernel/sched/mod.rs`
- **MAX_TASKS:** 32 عملية (مُوحَّد في `task.rs`)
- **KERNEL_STACK_PAGES:** 2 (= 8KB لكل عملية)
- **`tick()`:** يُستدعى من Timer IRQ كل ~10ms
- **`yield_now()`:** تنازل طوعي عن CPU (من SYS_YIELD)
- **الحالات:** Ready, Running, Blocked, Exited, Dead

### هيكل Task — `kernel/sched/task.rs`
```rust
struct Task {
    pid: u64,
    state: TaskState,
    aspace_root: u64,              // CR3 — جدول صفحات خاص
    kernel_stack_top: u64,         // → TSS.rsp0 + percpu.kernel_rsp
    context: CpuContext,           // r15,r14,r13,r12,rbx,rbp,rsp,rflags,rip
    ports: [IpcPort; 16],          // منافذ IPC (capability-based)
    last_sender_pid: u64,
    arch_ctx: ArchContext,         // 512B FXSAVE area (XMM/FPU state)
}
```

### CpuContext — المسجلات المحفوظة
```rust
#[repr(C)]
struct CpuContext {
    r15: u64, r14: u64, r13: u64, r12: u64,    // callee-saved
    rbx: u64, rbp: u64,                          // callee-saved
    rsp: u64,                                     // stack pointer
    rflags: u64,                                  // processor flags
    rip: u64,                                     // unused (ret addr on stack)
}
```

### IpcPort — Capability-Based IPC
```rust
struct IpcPort {
    target_slot: usize,    // slot العملية المستهدفة
    active: bool,          // هل المنفذ مفعّل
}
const MAX_PORTS: usize = 16;  // ⚠️ السقف الفعلي لعدد الخدمات
```

### tick_inner — منطق الجدولة
```
tick_inner(from_yield: bool):
  1. TICK_COUNT += 1
  2. لو !INITIALIZED → return (قبل sched::init)
  3. البحث عن العملية التالية (Round-Robin):
     - next = (CURRENT + 1) % MAX_TASKS
     - تخطي: None, Blocked, Exited, Dead
     - لو دار دورة كاملة بدون Ready → return
  4. لو next == CURRENT → return (نفس العملية)
  5. [abi-test] لو from_yield → SWITCH_COUNT++
  6. تحديث حالات: old.Running→Ready, next→Running
  7. استخراج: new_rsp, new_cr3, new_kstack
  8. set_kernel_stack(new_kstack) — TSS.rsp0 + gs:[0]
  9. context_switch(old_rsp_ptr, new_rsp, new_cr3, new_kstack, old_fx, new_fx)
```

### spawn_from_elf — إطلاق عملية من ELF64

```
spawn_from_elf(elf_data):
  ┌─── تحضير ──────────────────────────────────────────────
  │ 1. parse_elf64(elf_data) → ElfInfo (entry + segments)
  │ 2. البحث عن slot فارغ في TASKS[]
  │ 3. create_user_address_space() → proc_aspace (PML4 جديد)
  │
  ├─── مكدس النواة ────────────────────────────────────────
  │ 4. تخصيص 2 صفحات (8KB) للـ kernel stack
  │ 5. ربطها في boot CR3 وفي proc_aspace
  │ 6. تصفير الصفحات (أمان: منع تسريب بيانات)
  │ 7. حفظ العناوين الفيزيائية في KSTACK_PHYS[slot]
  │
  ├─── Cross-Map Kernel Stacks ────────────────────────────
  │ 8. لكل عملية موجودة s:
  │    a. ربط مكدس s في proc_aspace الجديد
  │    b. ربط المكدس الجديد في aspace_root العملية s
  │    ⚠️ ضروري: context_switch يبدل RSP قبل CR3
  │
  ├─── تحميل ELF Segments ────────────────────────────────
  │ 9. لكل PT_LOAD segment:
  │    a. حساب الصفحات المطلوبة
  │    b. فحص صفحات مشتركة (page boundary overlap):
  │       - لو الصفحة مربوطة → get_mapped_phys + update_page_flags_in
  │       - لو جديدة → alloc_frame + zero + map_page_in
  │    c. نسخ البيانات (file_size) + تصفير BSS (mem_size - file_size)
  │    d. الصلاحيات: executable → PTE_USER
  │                   writable  → PTE_WRITABLE | PTE_USER | PTE_NO_EXEC
  │                   readonly  → PTE_USER | PTE_NO_EXEC
  │
  ├─── مكدس المستخدم ─────────────────────────────────────
  │10. alloc_frame + zero + map_page_in (4KB, NX|WRITABLE|USER)
  │    user_stack_top = USER_STACK_BASE + slot*0x10000 + 4096 - 8
  │    ⚠️ RSP%16 == 8 عند _start (ABI requirement)
  │
  ├─── Fake Context Switch Frame ──────────────────────────
  │11. كتابة على kernel stack (من الأعلى للأسفل):
  │    [top-8]  = user_trampoline    ← ret addr
  │    [top-16] = rbx = 0
  │    [top-24] = rbp = 0
  │    [top-32] = r12 = ELF entry   ← user RIP
  │    [top-40] = r13 = user_stack  ← user RSP
  │    [top-48] = r14 = 0
  │    [top-56] = r15 = 0
  │    [top-64] = RFLAGS = 0x02     ← IF=0 (حتى iretq)
  │    saved_rsp = top - 64
  │
  └─── تسجيل العملية ──────────────────────────────────────
  12. TASKS[slot] = Task { pid, Ready, proc_aspace, kstack_top, ... }
  13. NEXT_PID += 1
  14. serial_log!(spawn info)
```

### user_trampoline — الانتقال لـ Ring 3

```asm
user_trampoline:              ; naked function
  swapgs                      ; kernel GS → user GS
  push 0x1B                   ; SS = USER_DS (0x18 | 3)
  push r13                    ; RSP (user stack)
  push 0x202                  ; RFLAGS (IF=1)
  push 0x23                   ; CS = USER_CS (0x20 | 3)
  push r12                    ; RIP (user entry)
  iretq                       ; → Ring 3! 🚀
```

---

## 10. نظام IPC

### الآلية: Mailbox Queue + Capability Ports
- **MAILBOX_QUEUE_SIZE:** 16 رسالة لكل عملية
- **MAX_MSG_LEN:** 256 بايت
- **MAX_PORTS:** 16 منفذ لكل عملية
- كل عملية لديها طابور رسائل (ring buffer): `head` + `count`
- SYS_RECV / SYS_RECV2 → blocking: لو الطابور فارغ → `block_current_task()` + `yield_now()`
- SYS_SEND → يُضاف للطابور + `wake_task(dest_slot)`
- ⚠️ عند امتلاء الطابور: SYS_SEND يرجع `u64::MAX - 2` — الرسالة تُفقد!

### SYS_RECV2 — استقبال مع reply_port
- **المشكلة القديمة:** SYS_RECV يرجع فقط طول الرسالة → init كان يستخدم `sender_pid - 2` لحساب المنفذ
- **الحل:** SYS_RECV2 يُرجع قيمة مركّبة: `rax = (reply_port << 32) | copy_len`
- الكرنل يبحث في ports المستقبل عن منفذ يشير لـ slot المرسل (`find_reply_port`)
- لو المرسل ميت (Exited/Dead) → reply_port = 0xFFFFFFFF (None)

### Capability-Based IPC
- بدل إرسال رسائل لأي PID، كل عملية تملك **منافذ (ports)** محددة
- كل منفذ يشير لـ slot عملية أخرى
- **المنافذ تُمنح فقط من النواة** — لا يمكن تزويرها من userspace

### kernel_grant_port_pair(slot_a, slot_b) — ربط ثنائي
```
1. slot_a (init): أول منفذ فارغ → يشير لـ slot_b
2. slot_b (خدمة): ports[0] = init (محجوز دائماً)
```

> ⚠️ لو نفدت منافذ init (MAX_PORTS=16) → يفشل بصمت → خدمة يتيمة!

### Security Model
- SYS_SEND: `arg1 = port_index` (ليس PID!) → `resolve_port()` → slot فعلي
- SYS_SPAWN: فقط PID 1 (init) يستطيع إطلاق عمليات
- SYS_READ_KEY: فقط `INPUT_SERVER_PID` يستطيع قراءة لوحة المفاتيح
- كل مؤشر من Ring 3 يمر عبر `validate_user_buffer()` قبل القراءة/الكتابة

---

## 11. Per-CPU و GS/SwapGS

### البنية
```rust
#[repr(C)]
struct PerCpu {
    kernel_rsp: u64,       // [gs:0]  — مكدس النواة
    user_rsp: u64,         // [gs:8]  — مكان مؤقت لـ RSP المستخدم
    current_task_ptr: u64, // [gs:16] — مؤشر العملية الحالية (مستقبلي)
}
```

### MSRs
```
IA32_GS_BASE        (0xC0000101) = user mode: 0
IA32_KERNEL_GS_BASE (0xC0000102) = kernel mode: &PER_CPU
```

### Invariant (🔴 حرج — يجب الحفاظ عليه دائماً)
```
User mode:   GS_BASE = 0,           KERNEL_GS_BASE = percpu_addr
Kernel mode: GS_BASE = percpu_addr, KERNEL_GS_BASE = 0
```

### جميع مواقع swapgs في الكود
| # | الموقع | الاتجاه | الشرط |
|---|--------|---------|-------|
| 1 | `syscall_entry.asm` (أول سطر) | user→kernel | دائماً |
| 2 | `syscall_entry.asm` (قبل sysret) | kernel→user | دائماً |
| 3 | `timer_entry_asm` (دخول) | user→kernel | فقط لو RPL=3 |
| 4 | `timer_entry_asm` (خروج) | kernel→user | فقط لو RPL=3 |
| 5 | `user_trampoline` (قبل iretq) | kernel→user | دائماً |
| 6 | `kernel_main` (بعد percpu::init) | bootstrap | مرة واحدة |
| 7 | `nmi_handler` (paranoid دخول) | user→kernel | لو gs_base < 0xFFFF... |
| 8 | `nmi_handler` (paranoid خروج) | kernel→user | لو gs_base < 0xFFFF... |

---

## 12. Framebuffer

### التهيئة
```
1. UEFI Bootloader يقرأ GOP (Graphics Output Protocol):
   - phys_base, width, height, pixels_per_scan_line, pixel_format
2. البوتلودر يملأ BootInfo.framebuffer (FramebufferBootInfo)
3. mm::init(boot) يستدعي apply_framebuffer_map(boot.framebuffer):
   a. phys_base, pitch, width, height, bpp من BootInfo
   b. bpp < 15 → skip (ليس RGB)
   c. حساب الصفحات: pages = (pitch * height + 0xFFF) / 0x1000
   d. لكل صفحة: map_page_in(cr3, FB_VIRT_BASE + i*4096, phys + i*4096, PTE_WRITABLE | PTE_PCD)
   e. FB_INFO = FramebufferInfo { phys, virt, pitch, w, h, bpp, r/g/b_pos, bytes_pp }
```

### FramebufferInfo
```rust
struct FramebufferInfo {
    phys_addr:  u64,  virt_addr: u64,
    pitch:      u32,  width:     u32,     height: u32,
    bpp:        u8,   r_pos:     u8,      g_pos:  u8,      b_pos: u8,
    bytes_pp:   u8,   // bpp/8 (عادة 3 لـ BGR24)
}
```

### ⚠️ PTE_PCD على FB
ضروري مع KVM: منع Write-Back + MMIO conflict.
بدونه → Machine Check Exception (MCE #18).
مع KVM الكتابات تمر عبر VM exits → بطيئة لكن صحيحة.

### تحسين الأداء في Syscalls الرسومية
- `SYS_DRAW_FB`: كتابة `u32` بدل byte-by-byte (4x أسرع)
- `SYS_FILL_FB_RECT`: pattern 3×u32 لكل 4 بكسلات BGR24 (4x أسرع)
  ```
  u0 = [B,G,R,B]
  u1 = [G,R,B,G]
  u2 = [R,B,G,R]
  → 4 بكسلات بـ 3 u32 writes
  ```

---

## 13. ELF Loader — `kernel/elf/mod.rs`

### الدعم
- ELF64 فقط (class=2, little-endian)
- x86_64 (machine=0x3E) — يُفحص عبر `arch::ELF_MACHINE`
- يقرأ PT_LOAD segments فقط
- حد أقصى: 8 segments

### هياكل البيانات
```rust
struct Elf64Header {
    e_ident: [u8; 16],    // magic + class + endian
    e_type: u16,           // ET_EXEC=2
    e_machine: u16,        // EM_X86_64=0x3E
    e_entry: u64,          // 🔴 نقطة الدخول
    e_phoff: u64,          // إزاحة Program Headers
    e_phentsize: u16,      // حجم كل PH entry
    e_phnum: u16,          // 🔴 عدد PH entries
    ...
}

struct Elf64Phdr {
    p_type: u32,     // PT_LOAD=1
    p_flags: u32,    // PF_R=4, PF_W=2, PF_X=1
    p_offset: u64,   // إزاحة في الملف
    p_vaddr: u64,    // 🔴 العنوان الافتراضي
    p_filesz: u64,   // 🔴 بيانات من الملف
    p_memsz: u64,    // 🔴 حجم في الذاكرة (≥ filesz → BSS)
    ...
}
```

### آلية التحميل
```
1. فحص: Magic ✓, class=64 ✓, endian=LE ✓, machine=0x3E ✓
2. قراءة Program Headers
3. لكل PT_LOAD segment:
   a. حساب الصفحات: start_page..end_page
   b. فحص page boundary overlap (segment يشارك صفحة مع segment سابق)
   c. لو مشترك: get_mapped_phys → update_page_flags_in
   d. لو جديد: alloc_frame → zero → map_page_in
   e. نسخ file data + تصفير BSS
4. صلاحيات: PF_X → executable, PF_W → writable, PF_R → readable
5. إرجاع ElfInfo { entry_point, segments[], segment_count }
```

---

## 14. الخدمات (Services Architecture)

```
                    ┌──────────────┐
                    │   Kernel     │
                    │  (Ring 0)    │
                    └──────┬───────┘
                           │ syscalls + IPC
            ┌──────────────┼──────────────────┐
            │              │                  │
    ┌───────▼──────┐ ┌─────▼──────┐  ┌────────▼───────┐
    │ init (PID 1) │ │ vfs_server │  │ display_server │
    │ مدير خدمات  │ │  (PID 2)   │  │    (PID 3)     │
    └───────┬──────┘ └────────────┘  └────────┬───────┘
            │                                 │
    ┌───────▼──────┐                 ┌────────▼───────┐
    │ input_server │                 │   demo_app     │
    │   (PID 4)    │                 │    (PID 5)     │
    └──────────────┘                 └────────────────┘
```

### موقع الخدمات في نظام الملفات
```
⚠️ الخدمات ليست داخل مجلد qet4/ — هي في مجلد شقيق:

../services/init/               ← relative to qet4/
../services/vfs_server/
../services/display_server/
../services/input_server/
../services/demo_app/           ← (أو ../tamra/services/ حسب build.sh)
```

### كيف تُدمج الخدمات في النواة
```rust
// في kernel/core/lib.rs — يُحمّل ELF كـ byte array في وقت البناء
static INIT_ELF: &[u8] = include_bytes!(
    "../../../services/init/target/x86_64-qet4-user/release/init"
);
```

### ربط IPC بعد كل Spawn
```
النواة تُنشئ قنوات IPC يدوياً بعد كل spawn:
  1. kernel_grant_port_pair(init_slot, service_slot)
     - Port 0 في الخدمة → init دائماً
     - init يحصل على أول منفذ فارغ → الخدمة

حالة خاصة — demo_app ↔ display_server:
  - قناة إضافية: kernel_grant_port_pair(demo_slot, disp_slot)
  - تسمح لـ demo_app بإرسال أوامر رسم مباشرة لـ display_server
```

---

## 15. طبقة تجريد المعمارية (Architecture Abstraction Layer)

### الهدف
فصل الكود الخاص بالمعالج (x86_64) عن بقية النواة بحيث يمكن إضافة ARM64 لاحقاً.

### الهيكل
```
kernel/arch/
├── mod.rs           ← الواجهة الموحّدة (cfg-switching)
├── x86_64/          ← التنفيذ الفعلي
└── aarch64/         ← stubs (todo!())
```

### كيف يعمل التبديل
```rust
// arch/mod.rs
#[cfg(target_arch = "x86_64")]
pub mod x86_64;
#[cfg(target_arch = "x86_64")]
pub use x86_64 as current;     // ← "current" = المعمارية النشطة

#[cfg(target_arch = "aarch64")]
pub mod aarch64;
#[cfg(target_arch = "aarch64")]
pub use aarch64 as current;
```

### الواجهات المُصدّرة
```rust
// CPU operations
pub use current::cpu::{irq_save, irq_restore, irq_enable, irq_disable,
                       halt, idle, set_kernel_stack, user_trampoline};

// MMU operations
pub use current::mmu::{user_root, set_user_root, flush, fault_addr};

// EOI
pub unsafe fn eoi(irq: u8) { current::eoi(irq) }

// Architecture context (FPU/SSE state)
pub use current::context::ArchContext;

// Constants
pub const ELF_MACHINE: u16 = current::ELF_MACHINE;
pub const VGA_TEXT_BASE: usize = current::VGA_TEXT_BASE;
```

### القاعدة الذهبية
**بقية النواة تستورد من `crate::arch` فقط — لا `arch::x86_64::` مباشرة.**

---

## 16. حالة منفذ AArch64

### ما هو موجود
كل ملف في `arch/aarch64/` يحتوي stubs بـ `todo!()`:

| الملف | الوظيفة | الحالة |
|-------|---------|--------|
| `cpu.rs` | irq_save/restore, halt, idle, set_kernel_stack | todo!() |
| `mmu.rs` | TTBR0_EL1, FAR_EL1, TLBI | todo!() |
| `context.rs` | FPSIMD state (528B placeholder) | هيكل جاهز |
| `serial.rs` | UART PL011 | todo!() |
| `idt.rs` | VBAR_EL1 exception vector | todo!() |
| `keyboard.rs` | USB HID | stub (None) |
| `vga_output.rs` | TextOutput | stub (no-op) |

### ثوابت PTE المعرّفة (ARM Stage 1)
```rust
PTE_PRESENT  = 1 << 0    // Valid bit
PTE_WRITABLE = 0          // ARM: writable by default, AP restricts
PTE_USER     = 1 << 6    // AP[1] = EL0 access
PTE_PCD      = 0          // No direct equivalent (MAIR index)
PTE_HUGE     = 0          // Block descriptor (level-dependent)
PTE_NO_EXEC  = 1 << 54   // UXN (Unprivileged Execute Never)
```

### Custom Target: `aarch64-qet4.json`
```json
{
  "llvm-target": "aarch64-unknown-none",
  "arch": "aarch64",
  "disable-redzone": true,
  "relocation-model": "static",
  "features": "+strict-align"
}
```

---

## 17. سياق المعمارية (ArchContext) — FXSAVE/FXRSTOR

### المشكلة
بدون حفظ/استعادة حالة FPU/SSE عند context switch:
- XMM0-XMM15 تتسرب بين العمليات ← **ثغرة أمنية**
- عمليات حسابية (float, SIMD) تُعطي نتائج خاطئة

### الحل: ArchContext في كل Task
```rust
// arch/x86_64/context.rs
#[repr(C, align(16))]           // ⚠️ FXSAVE يتطلب محاذاة 16-byte
struct FxsaveArea([u8; 512]);

pub struct ArchContext {
    fxsave: FxsaveArea,
}
```

### ما يحفظه FXSAVE (512 bytes)
```
Offset   الحجم   المحتوى
──────   ──────  ──────────────────
0x000    2       FCW (x87 Control Word)
0x002    2       FSW (x87 Status Word)
0x004    1       FTW (x87 Tag Word)
0x006    2       FOP (x87 Opcode)
0x008    8       FIP (x87 Instruction Pointer)
0x010    8       FDP (x87 Data Pointer)
0x018    4       MXCSR (SSE Control/Status)
0x01C    4       MXCSR_MASK
0x020    128     ST0-ST7 (x87 FPU registers)
0x0A0    256     XMM0-XMM15 (128-bit SSE registers)
```

### كيف يُستخدم في context_switch.asm
```asm
context_switch(old_rsp_ptr, new_rsp, new_cr3, new_kstack, old_fxsave, new_fxsave):
  fxsave  [r8]              ; ← r8 = old_fxsave (حفظ العملية القديمة)
  ; ... حفظ/استعادة GPR + CR3 ...
  fxrstor [r9]              ; ← r9 = new_fxsave (استعادة العملية الجديدة)
  ret
```

### ⚠️ ملاحظات حرجة
1. **المحاذاة:** `FxsaveArea` مع `#[repr(align(16))]` — بدونها → #GP
2. **الـ idle task:** تُهيّأ بـ `[0u8; 512]` — FXRSTOR يقبل كل أصفار
3. **r9 caller-saved:** لا يُحفظ/يُستعد على المكدس لأن context_switch غير قابل للإعادة

---

## 18. نظام الخطوط والكونسول — `kernel/drivers/font.rs`

### PSF1 Font Format
```
Header (4 bytes):
  [0] magic0 = 0x36
  [1] magic1 = 0x04
  [2] mode
  [3] char_size = 16 (height)

Glyph data: 256 glyphs × 16 bytes each = 4096 bytes
كل صف = 1 byte = 8 بتات (bit 7 = leftmost pixel)
```

### الخط المدمج
```rust
const FONT_DATA: &[u8] = include_bytes!("font_data.psf");  // Terminus 8×16
const CHAR_W: usize = 8;   // عرض الحرف بالبكسل
const CHAR_H: usize = 16;  // ارتفاع الحرف بالبكسل
```

### draw_char — رسم حرف واحد
```
draw_char(fb, x, y, c, fg, bg):
  1. Bounds check: x+8 ≤ width, y+16 ≤ height
  2. Glyph lookup: offset = 4 + c * 16
  3. لكل صف (0..16):
     a. bits = FONT_DATA[glyph + row]
     b. لكل عمود (0..8):
        - لو bit مُفعّل → fg color
        - لو bit مُطفأ → bg color
        - كتابة بكسل عبر write_volatile
```

### FbConsole — Terminal فوق الـ Framebuffer
```rust
struct FbConsole {
    fb: FramebufferInfo,
    col: usize, row: usize,     // موقع المؤشر (بالحروف)
    fg: (u8, u8, u8),           // لون النص (R,G,B)
    bg: (u8, u8, u8),           // لون الخلفية
    cols: usize, rows: usize,   // أبعاد الشاشة (بالحروف)
}
```

**العمليات:**
- `clear()`: مسح الشاشة بلون الخلفية (pixel-by-pixel)
- `put_char(c)`: رسم حرف + تقدم المؤشر + \n handling + scroll
- `print(s)`: طباعة سلسلة نصية
- `scroll()`: نسخ كل صف للأعلى + مسح آخر صف

---

## 19. طبقة تجريد العتاد (HAL) — `kernel/hal/mod.rs`

### التصميم
```rust
pub enum Color {
    Black, Red, Green, Yellow, Blue, Magenta, Cyan, White,
    DarkGray, LightRed, LightGreen, LightYellow,
    LightBlue, LightMagenta, LightCyan, LightGray,
}

pub trait TextOutput {
    fn write_str(&mut self, s: &str);
    fn write_colored(&mut self, s: &str, fg: Color, bg: Color);
    fn clear(&mut self);
}
```

### التنفيذ: VgaTextOutput — `arch/x86_64/vga_output.rs`
```rust
impl TextOutput for VgaTextOutput {
    fn write_str(&mut self, s: &str) {
        vga::WRITER.lock().write_str(s);    // ← يستخدم VGA driver
    }
    fn write_colored(&mut self, s: &str, fg: HalColor, bg: HalColor) {
        vga::WRITER.lock().write_colored_raw(s, map_color(fg), map_color(bg));
    }
    fn clear(&mut self) {
        vga::WRITER.lock().clear();
    }
}
```

**map_color:** يحوّل من `hal::Color` (16 لون HAL) إلى `vga::Color` (16 لون VGA)
- `HalColor::Yellow` → `vga::Color::Brown` (VGA لا يملك Yellow مباشرة)
- `HalColor::LightYellow` → `vga::Color::Yellow`

---

## 20. درايفر VGA Text Mode — `kernel/drivers/vga.rs`

### Memory-Mapped I/O
```
العنوان: 0xB8000 (VGA_TEXT_BASE)
الحجم:   80 × 25 × 2 = 4000 bytes
كل خانة: [ASCII byte][Attribute byte]
          Attribute: [bg(4)][fg(4)]
```

### Writer
```rust
pub struct Writer {
    col: usize, row: usize,
    fg: Color, bg: Color,
}

static WRITER: spin::Mutex<Writer> = ...;  // حماية thread-safe
```

- `write_byte()`: كتابة volatile + auto-newline عند col ≥ 80
- `write_str()`: فلترة ASCII (0x20..=0x7E, \n, \r) → باقي = 0xFE
- `new_line()`: scroll لو row ≥ 24 (نسخ char-by-char عبر volatile)
- `clear()`: 25 × clear_row

---

## 21. نظام Serial Debugging — `kernel/arch/x86_64/serial.rs`

### COM1 UART Configuration
```
Baud Rate:  115200
Data Bits:  8
Parity:     None
Stop Bits:  1
FIFO:       Enabled (14-byte threshold)
Flow:       DTR + RTS
```

### Ports المستخدمة
```
0x3F8  THR/RBR  (Transmit/Receive Buffer)
0x3F9  IER      (Interrupt Enable — disabled)
0x3FA  FCR      (FIFO Control)
0x3FB  LCR      (Line Control)
0x3FC  MCR      (Modem Control)
0x3FD  LSR      (Line Status — bit 5 = THRE)
```

### serial_log! Macro
```rust
#[macro_export]
macro_rules! serial_log {
    ($($arg:tt)*) => {{
        use core::fmt::Write;
        let _ = write!(
            $crate::arch::current::serial::Serial,
            $($arg)*
        );
    }};
}
```

**يعمل من أول سطر** بعد `early_init()` — قبل VGA، قبل PMM، قبل أي شيء.

### Timeout Protection
```rust
pub unsafe fn write_byte(b: u8) {
    let mut timeout = 100_000u32;
    while inb(0x3FD) & 0x20 == 0 {    // انتظر THRE
        timeout = timeout.wrapping_sub(1);
        if timeout == 0 { return; }    // لا تعلق!
    }
    outb(0x3F8, b);
}
```

---

## 22. واجهة برمجة المستخدم (qet4_api)

### الهدف
**العقد المقدس** بين النواة والعالم الخارجي.
أرقام الاستدعاءات وتوقيعاتها **لا تتغير أبداً**.

### Syscall ABI
```
rax = رقم الاستدعاء
rdi = arg1,  rsi = arg2,  rdx = arg3,  r10 = arg4
                                         ↑ ليس rcx! (syscall يكتب RIP في rcx)
rax = القيمة المرجعة
```

### Clobbered Registers
```
rcx  ← syscall يكتب RIP
r11  ← syscall يكتب RFLAGS
r8   ← الكرنل ينفذ: mov r8, r10 (arg translation)
r9   ← الكرنل يدفعه/يسحبه
r10  ← يُستخدم كـ arg4
```

**كل syscallN() في qet4_api يعلن عن هذه كـ clobbers:**
```rust
out("rcx") _, out("r11") _, out("r8") _, out("r9") _, out("r10") _,
```

### FbInfo — بنية معلومات الـ Framebuffer
```rust
#[repr(C)]
pub struct FbInfo {
    pub width:  u32,
    pub height: u32,
    pub pitch:  u32,
    pub fmt:    u32,  // bytes_pp | (r_pos<<8) | (g_pos<<16) | (b_pos<<24)
}
```

### SYS_SPAWN — تفاصيل arg4 (port_outptr)
```rust
pub fn spawn(elf_data: &[u8]) -> Result<(u64, usize), u64> {
    let mut port_out: u64 = u64::MAX;  // sentinel
    asm!(
        "syscall",
        in("rdi")  elf_data.as_ptr(),
        in("rsi")  elf_data.len(),
        in("r10")  &mut port_out,       // ← arg4: الكرنل يكتب port_index هنا
        ...
    );
    // port_out الآن = رقم المنفذ الذي يشير لـ الخدمة الجديدة
}
```

---

## 23. برامج المستخدم (User Space)

### Custom Target: `x86_64-qet4-user.json`
```json
{
  "llvm-target": "x86_64-unknown-none",
  "os": "none",
  "disable-redzone": true,
  "relocation-model": "static",
  "code-model": "large"         // ← ELF بعناوين عالية (0x8001_0000+)
}
```

### Linker Script: `user/linker.ld`
```
ENTRY(_start)
. = 0x80010000;                 // بداية كود المستخدم
.text : ALIGN(4096)  { *(.text._start) *(.text .text.*) }
.rodata : ALIGN(4096)
.data : ALIGN(4096)
.bss : ALIGN(4096)
```

### hello — أول برنامج ELF حقيقي
```rust
#![no_std]
#![no_main]
use qet4_api;

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    qet4_api::print("[Hello] First real ELF program on QOS!\n");
    qet4_api::exit();
}
```

### spin — companion لاختبار callee-saved
```rust
loop {
    // وضع أنماط مميزة في r12-r15 ثم yield
    asm!("syscall",
        inout("r12") 0xDEAD_C0DE_0012 => r12,
        inout("r13") 0xDEAD_C0DE_0013 => r13,
        inout("r14") 0xDEAD_C0DE_0014 => r14,
        inout("r15") 0xDEAD_C0DE_0015 => r15,
        ...
    );
    // التحقق أن الأنماط لم تتغير
    if r12 != 0xDEAD_C0DE_0012 || ... {
        panic!("callee-saved clobbered!");
    }
}
```

---

## 24. إطار اختبار ABI (ABI Self-Test Framework)

### الهدف
التحقق من صحة:
1. **arg translation:** وصول 4 معاملات من userspace للكرنل بشكل صحيح
2. **callee-saved registers:** حفظ/استعادة r12-r15, rbx, rbp عبر context switch
3. **context switch count:** yield يتسبب فعلاً في تبديل العملية

### Feature Flags
```
الكرنل:     cargo build --features abi-test-input
input_server: cargo build --features abi-selftest --target-dir target_abi
qet4_api:    abi-selftest feature (SYS_ARG_ECHO=98, SYS_GET_SWITCH_COUNT=99)
```

### Syscalls الاختبارية (feature-gated)
```
98  SYS_ARG_ECHO:
    الكرنل يحسب: a1 ^ a2.rotate_left(1) ^ a3.rotate_left(2) ^ a4.rotate_left(3)
    المستخدم يحسب نفس القيمة → يقارن → لو مختلفة = arg translation broken

99  SYS_GET_SWITCH_COUNT:
    يُعيد عداد yield context switches (AtomicU64)
    يتحقق أن yield فعلاً يُبدّل العملية
```

### تشغيل الاختبار
```bash
./tools/build.sh --abi-test

# يبني:
# 1. input_server + abi-selftest → target_abi/
# 2. spin companion
# 3. kernel + abi-test-input (يُدمج نسخة الاختبار)
# 4. QEMU headless + COM1 capture
# 5. grep "ABI self-test OK" → PASS/FAIL
```

---

## 25. تدفق Context Switch الكامل

```
Timer IRQ أو SYS_YIELD
         │
         ▼
   tick_inner(from_yield)
         │
         ▼
   البحث عن next (Round-Robin)
         │
   next != CURRENT?
   ├─ لا → return (لا تبديل)
   └─ نعم ↓
         │
   تحديث حالات:
   old.Running → Ready
   next → Running
         │
   set_kernel_stack(new_kstack):
   ├─ TSS.rsp0 = new_kstack
   └─ gs:[0]   = new_kstack
         │
         ▼
   context_switch(old_rsp_ptr, new_rsp, new_cr3, new_kstack, old_fx, new_fx)
         │
         ▼ (Assembly)
   ┌────────────────────────────────────────────────────────────────┐
   │ 1. FXSAVE [old_fxsave]        حفظ XMM/FPU العملية القديمة   │
   │ 2. push rbx,rbp,r12-r15       حفظ callee-saved              │
   │ 3. pushfq                     حفظ RFLAGS                    │
   │ 4. [old_rsp_ptr] = RSP        حفظ RSP القديم                │
   │ 5. RSP = new_rsp              ⚠️ قبل CR3!                   │
   │    (المكدس الجديد مربوط في كلا الجدولين بفضل cross-mapping)  │
   │ 6. لو CR3 ≠ new_cr3:         │
   │    mov CR3, new_cr3            تبديل جدول الصفحات            │
   │ 7. popfq                      استعادة RFLAGS                │
   │ 8. pop r15-r12,rbp,rbx        استعادة callee-saved          │
   │ 9. FXRSTOR [new_fxsave]       استعادة XMM/FPU الجديدة       │
   │10. ret                        → عنوان العودة المحفوظ         │
   │    (أول مرة: → user_trampoline → iretq → Ring 3)             │
   │    (مرات لاحقة: → نقطة الانقطاع في tick_inner أو yield)     │
   └────────────────────────────────────────────────────────────────┘
```

### ⚠️ لماذا RSP قبل CR3؟
لو بدّلنا CR3 أولاً → المكدس القديم قد لا يكون مربوطاً في جدول صفحات العملية الجديدة → **Page Fault فوري!**

الحل: المكدس مربوط في **كلا** الجدولين (cross-mapping) → آمن تبديل RSP أولاً.

---

## 26. ملاحظات أمنية مهمة

### CVEs المُعالجة
| الرمز | الوصف | الحل |
|-------|-------|------|
| CVE-N2 | كل العمليات تشارك نفس جدول الصفحات | كل عملية لها CR3 مستقل |
| CVE-N4 | رسالة IPC واحدة فقط → فقدان رسائل | طابور رسائل (16 entries) |
| CVE-N5 | إرسال IPC لأي PID | Capability-based ports |

### ⚠️ نقاط حرجة يجب الانتباه لها
1. **TSS.rsp0 + percpu.kernel_rsp** يجب تحديثهما عند كل context switch — بدونهما المقاطعة/syscall التالي يستخدم مكدس خاطئ
2. **Cross-mapping kernel stacks:** كل kernel stack يجب أن يكون مربوطاً في كل CR3 — لأن context_switch يبدّل RSP قبل CR3
3. **swapgs invariant:** يجب الحفاظ على التوازن — أي خطأ يعني وصول لـ GS خاطئ (انظر جدول مواقع swapgs في القسم 11)
4. **SFMASK:** يخفي IF عند syscall entry — يمنع preemption أثناء تبديل المكدس
5. **PTE_PCD على FB:** ضروري مع KVM — بدونه machine check exception
6. **FXSAVE/FXRSTOR alignment:** يجب 16-byte — بدونها #GP
7. **zero_frame() على جداول الصفحات:** بدونها entries قديمة → corruption صامت
8. **validate_user_buffer() قبل كل قراءة/كتابة:** بدونها → kernel information leak أو privilege escalation
9. **INPUT_SERVER_PID cli/sti:** بدونها Timer قد يُجدوِل input_server قبل تسجيل PID → SYS_READ_KEY مرفوض
10. **port_outptr validation قبل spawn:** بدونها → عملية يتيمة بلا رابط

### هجمات مُحصّنة ضدها
| الهجوم | الحماية |
|--------|---------|
| Kernel memory read from Ring 3 | validate_user_buffer() |
| Kernel memory write from Ring 3 | validate_user_buffer() |
| Integer overflow in buffer range | checked_add() → None = reject |
| IPC spoofing (fake PID) | Capability ports (port_index not PID) |
| Unauthorized process spawn | PID 1 check in SYS_SPAWN |
| Keyboard sniffing | INPUT_SERVER_PID check in SYS_READ_KEY |
| XMM register leak | FXSAVE/FXRSTOR per context switch |
| Red zone corruption | `disable-redzone: true` in target JSON |
| Stack overflow in kernel | Guard pages (4KB gap before each kstack) |
| Double Fault infinite loop | IST1 = separate 8KB stack |

---

## 27. القيود المعروفة والديون التقنية

### القيود الحالية
| القيد | التأثير | الحل المستقبلي |
|-------|---------|----------------|
| MAX_TASKS = 32 | 32 عملية كحد أقصى | dynamic task array |
| MAX_PORTS = 16 | 16 خدمة كحد أقصى لكل عملية | expandable port table |
| MAX_MSG_LEN = 256 | رسائل صغيرة فقط | shared memory IPC |
| MAILBOX_QUEUE = 16 | فقدان رسائل عند الامتلاء | backpressure / flow control |
| Heap = 256KB ثابت | لا يتوسع تلقائياً | expand_heap() on demand |
| PMM = 128MB max | يتجاهل RAM فوق 128MB | BITMAP_SIZE = 2048+ |
| Single CPU فقط | لا SMP | per-CPU structures + locks |
| VGA text + FB معاً | ازدواجية الإخراج | إزالة VGA text بعد FB init |
| user linker path hardcoded | .cargo/config.toml يحتوي مسار مطلق | relative path |
| test_crash.sh path hardcoded | يشير لمسار قديم | استخدام $SCRIPT_DIR |
| kernel_grant_port_pair فشل صامت | خدمات يتيمة | إرجاع Result |
| لا تحرير ذاكرة عند exit | memory leak | dealloc frames + unmap pages |
| لا dealloc لـ kernel stacks | memory leak | reclaim on task exit |

### كود ميت / قديم
| الموقع | الوصف |
|--------|-------|
| `build_recv_program()` في lib.rs | بناء machine code يدوياً — استُبدل بـ ELF loader |
| `build_send_program()` في lib.rs | نفس السبب |
| `draw_test_square()` في lib.rs | اختبار FB من Phase 2 — لم يعد يُستدعى |
| `spawn_user_task()` في sched/mod.rs | استُبدل بـ `spawn_from_elf()` |
| `SYS_GET_SENDER` (syscall 6) | deprecated → يُستبدل بـ `SYS_RECV2` |
| `user_init.rs` مذكور في التوثيق القديم | حُذف — الآن يُستخدم ELF loader |

---

## 28. نظام البناء

### Toolchain
```
rustup toolchain:  nightly-2026-08-01
target (kernel):   x86_64-qet4.json (custom JSON)
target (bootldr):  x86_64-unknown-uefi (built-in Rust target)
target (user):     x86_64-qet4-user.json (custom JSON, code-model=large)
linker:            ld.lld-19
assembler:         nasm
ESP creator:       mtools (mformat + mcopy)
firmware:          OVMF.fd (UEFI) — /usr/share/ovmf/OVMF.fd
emulator:          qemu-system-x86_64
```

### .cargo/config.toml (الكرنل)
```toml
[build]
target = "x86_64-qet4.json"

[unstable]
build-std = ["core", "compiler_builtins", "alloc"]
build-std-features = ["compiler-builtins-mem"]
```

### خطوات البناء (tools/build.sh)
```
[1/8] بناء init               — cd services/init && cargo build --release
[2/8] بناء display_server     — cd services/display_server
[3/8] بناء vfs_server         — cd services/vfs_server
[4/8] بناء input_server       — cd services/input_server
[4b]  بناء demo_app           — cd services/demo_app
[5/8] بناء Rust kernel        — cargo build (يضم ELFs كـ include_bytes!)
[6/8] تجميع Assembly          — nasm (2 ملفات: syscall_entry + context_switch)
[7/8] ربط الكود               — ld.lld -T boot/linker.ld → qet4.elf
[8/8] بناء UEFI Bootloader   — cd bootloader && cargo build --target x86_64-unknown-uefi
      خلق disk.img (64MB FAT32 ESP):
          dd if=/dev/zero bs=1M count=64 → disk.img
          mformat -F -v QET4ESP :: → FAT32
          mmd ::/EFI/BOOT
          mcopy BOOTX64.EFI ::/EFI/BOOT/BOOTX64.EFI
          mcopy qet4.elf   ::/qet4.elf
```

### هيكل قرص UEFI ESP (disk.img)
```
disk.img (64MB, FAT32)
└── EFI/
    └── BOOT/
        └── BOOTX64.EFI    ← UEFI Bootloader (يُختاره OVMF تلقائياً)
/qet4.elf                  ← كرنل Qet4 (ELF64، يُحمَّل @ 0x100000)
```

### Custom Target (x86_64-qet4.json) — تفاصيل
```json
{
  "os": "none",
  "linker-flavor": "ld.lld",
  "linker": "ld.lld-19",
  "panic-strategy": "abort",
  "disable-redzone": true,           // ⚠️ حرج للنواة!
  "relocation-model": "static",
  "features": "-avx,-avx2,-avx512f"  // SSE مُفعّل، AVX معطّل
}
```

**لماذا disable-redzone؟**
Red zone = 128 bytes تحت RSP يستخدمها المترجم بدون تعديل RSP.
في النواة، المقاطعة تكتب على المكدس فوراً → تُفسد Red zone → corruption.

**لماذا -avx ولكن +sse؟**
- SSE: نحتاجها (FXSAVE/FXRSTOR تحفظ XMM registers)
- AVX: لا نحتاجها + تتطلب XSAVE/XRSTOR (أعقد) + ymm registers أكبر

### QEMU Launch (tools/run.sh)
```bash
qemu-system-x86_64 \
    -cdrom "$ISO" \
    -m 256M \
    -no-reboot -no-shutdown \
    -bios /usr/share/ovmf/OVMF.fd \    # UEFI boot
    -vga std \
    -display gtk \
    -serial stdio \                      # COM1 → terminal
    -d cpu_reset
```

---

## 29. المكتبات المحلية (libs/)

جميعها vendored (محلية، لا crates.io):

| المكتبة | الإصدار | الاستخدام |
|---------|---------|-----------|
| x86_64 | 0.15.5 | IDT, VirtAddr, InterruptStackFrame, PageFaultErrorCode |
| lazy_static | 1.5.0 | IDT static (spin_no_std feature) |
| spin | 0.9 | Mutex بدون std (VGA Writer, Heap) |
| volatile | - | قراءة/كتابة volatile |
| bit_field | - | معالجة bits |
| bitflags | - | أعلام bitwise |
| const_fn | - | دوال ثابتة |
| lock_api | - | واجهة أقفال |
| rustversion | - | فحص نسخة Rust |
| scopeguard | - | حراسة النطاق (RAII) |

---

## 30. رسم بياني للاعتماديات

```
┌──────────────────────────────────────────────────────────────────┐
│                        kernel/core/lib.rs                        │
│                        (نقطة الدخول)                              │
└────────────┬──────┬──────┬──────┬──────┬──────┬──────┬───────────┘
             │      │      │      │      │      │      │
     ┌───────▼──┐ ┌─▼──┐ ┌▼───┐ ┌▼────┐ ┌▼───┐ ┌▼───┐ ┌▼──────┐
     │   arch   │ │ mm │ │hal │ │sched│ │ipc │ │elf │ │drivers│
     │(mod.rs)  │ │    │ │    │ │     │ │    │ │    │ │       │
     └────┬─────┘ └─┬──┘ └────┘ └──┬──┘ └─┬──┘ └────┘ └───┬───┘
          │         │               │      │               │
    ┌─────▼─────┐   │          ┌───▼──┐   │         ┌─────▼─────┐
    │  x86_64/  │   │          │task.rs│   │         │ vga.rs    │
    │ aarch64/  │   │          └──────┘   │         │ font.rs   │
    └───────────┘   │                     │         └───────────┘
                    │                     │
              ┌─────▼─────┐         ┌────▼─────┐
              │vmm.rs     │         │mailboxes │
              │heap.rs    │         │dispatch  │
              └───────────┘         └──────────┘

────────────────── خارج النواة ──────────────────

┌──────────────────────────────────────────────────────────────────┐
│                         qet4_api/                                │
│              (واجهة syscall — العقد المقدس)                       │
└──────────────────────────┬───────────────────────────────────────┘
                           │
              ┌────────────┼────────────────┐
              │            │                │
        ┌─────▼────┐ ┌────▼─────┐  ┌───────▼──────┐
        │  init    │ │ display  │  │ input_server │
        │ (PID 1)  │ │ (PID 3)  │  │   (PID 4)    │
        └──────────┘ └──────────┘  └──────────────┘
              ┌────────────┐  ┌───────────────┐
              │ vfs_server │  │  demo_app     │
              │  (PID 2)   │  │   (PID 5)     │
              └────────────┘  └───────────────┘
```

---

## 31. أوامر مفيدة

```bash
# بناء وتشغيل
make run                            # build.sh + run.sh

# بناء فقط
make build                          # tools/build.sh

# تنظيف
make clean                          # cargo clean

# تشغيل مع GDB
make debug                          # QEMU -s -S + GDB on :1234

# اختبار ABI (headless)
./tools/build.sh --abi-test          # بناء + QEMU + فحص COM1 output

# ضغط للأرشيف
./pack.sh                           # → qet4-kernel.zip

# فحص crash
./tools/test_crash.sh               # QEMU -d int + grep check_exception
```

---

> **للمساهمين وأنظمة AI:** هذا الملف هو المرجع الأول.
> إذا أضفت ميزة جديدة (syscall، driver، خدمة)، **حدّث هذا الملف**.
> هذا يوفر آلاف التوكنز لأي جلسة مستقبلية.
