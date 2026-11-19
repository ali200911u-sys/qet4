# خطة التحقق الرسمي — Formal Verification Plan
## Qet4 UEFI Bootloader — Phase 2

---

## الهدف

تحويل البوتلودر من "يعمل على QEMU" إلى "مُثبَت رياضياً أنه صحيح" عبر:
- **توثيق رسمي** للحالات والشروط والضمانات
- **إثبات برمجي** بأداة Kani (Model Checker لـ Rust)

---

## هيكل مجلد proofs/

```
bootloader/proofs/
├── PLAN.md              ← أنت هنا — خريطة الطريق
├── SPEC_FSM.md          ← المواصفة الرسمية لآلة الحالات
├── SPEC_INVARIANTS.md   ← لا-متغيرات الذاكرة والمحاذاة
├── verify_elf.rs        ← إثباتات Kani لتحليل ELF
├── verify_mmap.rs       ← إثباتات Kani لخريطة الذاكرة
└── verify_gop.rs        ← إثباتات Kani لحسابات Framebuffer
```

---

## مراحل التنفيذ

### المرحلة أ — التوثيق الرسمي ✅ مكتملة

| الملف | المحتوى | الحالة |
|-------|---------|--------|
| `SPEC_FSM.md` | تعريف M=(S,Σ,δ,S₀,Sfinal) + إثبات الحتمية + إثبات انتهاء الحلقات | ✅ |
| `SPEC_INVARIANTS.md` | عدم التداخل + المحاذاة + عقود الدوال {P}/{Q} | ✅ |

---

### المرحلة ب — كود الإثبات (Kani Harnesses) ✅ مكتملة

#### verify_elf.rs

| الإثبات | ما يثبته |
|---------|---------|
| `verify_elf_bounds` | لا قراءة خارج حدود الملف، لا كتابة خارج الذاكرة المخصصة |
| `verify_elf_bss_zero` | BSS مُصفَّر بالكامل — كل بايت = 0 |
| `verify_elf_termination` | الحلقة على program headers تنتهي دائماً |
| `verify_elf_magic_check` | التحقق من Magic يمنع تحميل ملفات غير ELF |

#### verify_mmap.rs

| الإثبات | ما يثبته |
|---------|---------|
| `verify_mmap_bounds` | كل وصول يقع داخل MMAP_BUFFER (64KB) |
| `verify_mmap_no_overflow` | j × descriptor_size لا يفيض u64 |
| `verify_mmap_termination` | الحلقة تنتهي في descriptor_count خطوة |
| `verify_mmap_classification_complete` | كل descriptor يحصل على تصنيف |

#### verify_gop.rs

| الإثبات | ما يثبته |
|---------|---------|
| `verify_gop_no_overflow` | pitch × height ≤ u32::MAX |
| `verify_gop_page_count` | عدد صفحات الـ framebuffer محدود ومنطقي |
| `verify_gop_alignment` | العنوان الفيزيائي محاذٍ لـ 4096 |
| `verify_gop_no_overlap_with_kernel` | [FB_phys, FB_phys+FB_size) ∩ KernelRange = ∅ |
| `verify_gop_virt_addr_calc` | حساب virt_addr لا يفيض |

**إجمالي:** 13 إثباتاً تغطي كل الحالات الحرجة.

---

### المرحلة ج — التشغيل (لاحقاً)

#### 1. تثبيت Kani
```bash
cargo install --locked kani-verifier
cargo kani setup
```

#### 2. تشغيل الإثباتات
```bash
cd bootloader

# إثباتات ELF
cargo kani --harness verify_elf_bounds
cargo kani --harness verify_elf_bss_zero
cargo kani --harness verify_elf_termination
cargo kani --harness verify_elf_magic_check

# إثباتات خريطة الذاكرة
cargo kani --harness verify_mmap_bounds
cargo kani --harness verify_mmap_no_overflow
cargo kani --harness verify_mmap_termination
cargo kani --harness verify_mmap_classification_complete

# إثباتات GOP
cargo kani --harness verify_gop_no_overflow
cargo kani --harness verify_gop_page_count
cargo kani --harness verify_gop_alignment
cargo kani --harness verify_gop_no_overlap_with_kernel
cargo kani --harness verify_gop_virt_addr_calc

# أو تشغيل الكل دفعة واحدة
cargo kani --all-harnesses
```

#### 3. تفسير النتيجة
```
VERIFICATION:- SUCCESSFUL   ← الإثبات اكتمل، لا أخطاء ممكنة
VERIFICATION:- FAILED       ← وُجد counterexample يكسر الشرط
```

---

### المرحلة د — التكامل المستقبلي

بعد نجاح كل الإثباتات، نضيف للـ `tools/build.sh`:

```bash
# [0/8] التحقق الرسمي قبل البناء
echo "🔬 [0/8] تشغيل إثباتات Kani..."
cd bootloader && cargo kani --all-harnesses
```

يصبح البوتلودر مُثبَتاً رياضياً في كل `make build`.

---

## ملخص الضمانات بعد اكتمال الإثباتات

| الضمان | المصدر |
|--------|--------|
| لا buffer overflow في ELF loader | `verify_elf_bounds` |
| BSS مُصفَّر بالكامل | `verify_elf_bss_zero` |
| لا infinite loop | `verify_elf/mmap_termination` |
| لا integer overflow في حسابات الذاكرة | `verify_mmap_no_overflow`, `verify_gop_no_overflow` |
| الـ framebuffer لا يتداخل مع الكرنل | `verify_gop_no_overlap_with_kernel` |
| كل منطقة ذاكرة مُصنَّفة | `verify_mmap_classification_complete` |
| الانتقال S₀ → Sfinal حتمي | `SPEC_FSM.md` |
| شروط المحاذاة مضمونة | `SPEC_INVARIANTS.md` |

