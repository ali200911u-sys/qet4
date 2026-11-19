# SPEC_INVARIANTS — لا-متغيرات الذاكرة والمحاذاة

> **الغرض:** الصياغة الرياضية الكاملة لشروط سلامة الذاكرة في البوتلودر.

---

## 1. تعريف النطاقات (Memory Intervals)

```
KernelRange  = [0x100000, 0x100000 + kernel_size)
StackRange   = [KERNEL_STACK.start, KERNEL_STACK.end)    // 64KB static
MmapBuffer   = [MMAP_BUFFER.start,  MMAP_BUFFER.end)     // 64KB static
BootInfoRange= [&BOOT_INFO, &BOOT_INFO + sizeof(BootInfo))
```

---

## 2. لا-متغير عدم التداخل (Non-Overlapping Invariant)

```
I_overlap:
  KernelRange ∩ StackRange   = ∅
  KernelRange ∩ MmapBuffer   = ∅
  KernelRange ∩ BootInfoRange = ∅
  StackRange  ∩ MmapBuffer   = ∅
  StackRange  ∩ BootInfoRange = ∅
  MmapBuffer  ∩ BootInfoRange = ∅
```

**صياغة حدية:** لكل منطقتين [a, a+n) و [b, b+m):
```
[a, a+n) ∩ [b, b+m) = ∅  ⟺  a+n ≤ b  ∨  b+m ≤ a
```

---

## 3. لا-متغيرات المحاذاة (Alignment Invariants)

### A1 — محاذاة صفحات الكرنل
```
I_page_align:
  ∀ segment ∈ ELF.PT_LOAD:
    segment.paddr mod 4096 = 0
    segment.vaddr mod 4096 = 0
    segment.filesz ≤ segment.memsz
```

### A2 — محاذاة مكدس النواة
```
I_stack_align:
  stack_top = KERNEL_STACK.end
  stack_top mod 16 = 0     // System V AMD64 ABI: RSP يجب أن يكون ≡ 0 (mod 16) قبل CALL
```

### A3 — محاذاة BootInfo
```
I_bootinfo_align:
  &BOOT_INFO mod align_of::<BootInfo>() = 0
  sizeof(BootInfo) = BOOT_INFO_SIZE_EXPECTED  // يُفحص compile-time بـ assert_eq!
```

---

## 4. عقود الدوال (Function Contracts)

### 4.1 — load_kernel (elf.rs)

**{P} شروط الدخول:**
```
P_elf:
  file_data ≠ NULL
  file_size ≥ 64                          // ELF header size
  file_data[0..4] = [0x7F, 'E', 'L', 'F'] // Magic number
  file_data[4] = 2                        // EI_CLASS = ELFCLASS64
  file_data[5] = 1                        // EI_DATA  = ELFDATA2LSB
  file_data[18..20] = 62                  // e_machine = EM_X86_64
```

**{Q} شروط الخروج:**
```
Q_elf:
  entry_point ≥ 0x100000               // الكرنل فوق 1MB
  entry_point ≤ 0x400000               // الكرنل تحت 4MB (افتراض معقول)
  ∀ seg: physical_memory[seg.paddr .. seg.paddr + seg.filesz]
       = file_data[seg.offset .. seg.offset + seg.filesz]  // نسخ مضمون
  ∀ seg: physical_memory[seg.paddr + seg.filesz .. seg.paddr + seg.memsz]
       = 0x00                           // BSS مُصفَّر
  KernelRange = [0x100000, entry_point + max_offset)
```

### 4.2 — get_framebuffer (gop.rs)

**{P} شروط الدخول:**
```
P_gop:
  gop_ptr ≠ NULL
  gop.mode ≠ NULL
  gop.mode.info ≠ NULL
```

**{Q} شروط الخروج:**
```
Q_gop:
  phys_base mod 4096 = 0               // محاذاة الـ framebuffer
  width  ∈ [640, 4096]                 // نطاق معقول
  height ∈ [480, 2160]
  pitch  = pixels_per_scan_line × bytes_per_pixel
  pitch × height ≤ 2^32               // لا Integer Overflow (ضمان gop.rs)
  pitch × height ≤ available_VRAM     // لا تجاوز VRAM
```

### 4.3 — fill_boot_info (mmap.rs)

**{P} شروط الدخول:**
```
P_mmap:
  mmap_ptr ≠ NULL
  mmap_size > 0
  descriptor_size ≥ 48                 // حد EFI الأدنى
  mmap_size mod descriptor_size = 0   // مصفوفة صحيحة
  dest ≠ NULL
  capacity(dest.regions) ≥ mmap_size / descriptor_size
```

**{Q} شروط الخروج:**
```
Q_mmap:
  dest.memory_region_count ≤ MAX_MEMORY_REGIONS
  ∀ i < dest.memory_region_count:
    dest.regions[i].base mod 4096 = 0  // كل منطقة محاذاة لصفحة
    dest.regions[i].length mod 4096 = 0
  Σ dest.regions[i].length = total_physical_RAM  // لا فقدان لأي بايت
```

---

## 5. لا-متغير IF=0 (Interrupt Flag Invariant)

```
I_interrupts:
  عند الوصول لـ Sfinal: RFLAGS.IF = 0
```

**إثبات:** التسلسل في الكود:
1. `ExitBootServices` → UEFI يُعطّل مقاطعاته الداخلية
2. `asm!("cli")` → `RFLAGS.IF ← 0` (مضمون)
3. `asm!("mov rsp, {stk}; ...; jmp {entry}")` → لا مقاطعة تستطيع الحدوث بين CLI وJMP

---

## 6. ملخص اللا-متغيرات

| الرمز | الاسم | الشرط |
|-------|-------|-------|
| I_overlap | عدم التداخل | KernelRange ∩ StackRange ∩ MmapBuffer = ∅ |
| I_page_align | محاذاة الصفحات | ∀ seg.paddr mod 4096 = 0 |
| I_stack_align | محاذاة المكدس | stack_top mod 16 = 0 |
| I_bootinfo_align | محاذاة BootInfo | &BOOT_INFO محاذى |
| I_interrupts | المقاطعات | RFLAGS.IF = 0 عند القفز |
| I_no_overflow | لا فيضان | pitch × height ≤ 2³² |

