# 📜 `qet4_elf` — محلل ومفحّص ملفات البرامج النقي (Pure ELF64 Security Parser)

> **المسار:** `elf/`  
> **النوع:** مكتبة مجردة تماماً (`#![no_std]`)  
> **الترخيص:** LicenseRef-Custom (Qet4 Custom License)  
> **الاعتماديات الخارجية:** صفر (`[dependencies]` فارغة)  
> **المعمارية:** محلل ملفات ELF64 ثنائي دفاعي بدون أي تخصيص ديناميكي (Zero-Alloc)  

---

## 📌 نبذة عامة والوظيفة الهندسية (Overview & Architectural Role)

حزمة `qet4_elf` هي **البوابة الأمنية الحصرية لتحميل وتشغيل برامج فضاء المستخدم** في نظام Qet4 Microkernel.

في بيئة الأنظمة الموثوقة، يُعد تحليل الملفات التنفيذية الخام الواردة من وسائط التخزين أو الشبكة من أكثر النواقل عرضة للثغرات وهجمات حجب الخدمة (DoS) أو كسر عزل الذاكرة؛ لذا صُمم هذا المحلل وفق معايير أمنية دفاعية صارمة:
* **حماية فضاء النواة من الاختراق:** منع تحميل أي مقطع تنفيذي في عناوين الذاكرة العالية الخاصة بالنواة (`>= 0xFFFF_8000_0000_0000`).
* **انعدام التخصيص الديناميكي (`Zero-Alloc`):** مصفوفة ثابتة تسع حتى 8 مقاطع تحميل (`MAX_SEGMENTS = 8`)، مما يمنع هجمات استنزاف الذاكرة (Memory Exhaustion).
* **الحصانة من السلوك غير المعرف (`UB Prevention`):** قراءة الترويسات باستخدام `core::ptr::read_unaligned` لتفادي أخطاء المحاذاة في البايتات الخام.
* **التحقق الرياضي الشامل:** مثبت رياضياً بنسبة 100% عبر أداة **Kani** لاستحالة حدوث هلع (Panic-Free) واستحالة الالتفاف الحسابي (Overflow-Free).

```mermaid
flowchart TD
    subgraph Input["ملف تنفيذي خام (Raw ELF Bytes)"]
        ELF["بايتات ملف البرنامج في الذاكرة"]
    end

    subgraph SecurityGate["الصمامات الأمنية العشرة (10 Security Valves)"]
        direction TB
        V1["1. فحص الحجم والسحر (\\x7fELF)"]
        V2["2. التحقق من نمط 64-bit و Little-Endian"]
        V3["3. مطابقة المعمارية EM_X86_64 (0x3E)"]
        V4["4. فحص حدود جدول Program Headers بلا فيضان"]
        V5["5. التحقق من علاقة filesz <= memsz"]
        V6["6. حظر التداخل مع فضاء الكرنل vaddr < valid_end"]
        V7["7. حماية الذاكرة الفيزيائية: memsz <= 16MB"]
        
        V1 --> V2 --> V3 --> V4 --> V5 --> V6 --> V7
    end

    subgraph Output["نتيجة التحليل الآمنة (ElfInfo)"]
        INFO["ElfInfo\n• entry_point (نقطة الدخول)\n• segments (مقاطع PT_LOAD فقط)\n• segment_count (<= 8)"]
    end

    ELF --> V1
    V7 -->|اجتياز كافة الفحوصات| INFO
```

---

## 🛡️ الصمامات الأمنية العشرة (10 Defensive Security Valves)

تقوم دالة `parse_elf64()` بتطبيق 10 فحوصات متسلسلة قبل قبول أي بايت:

1. **حجم الملف الأدنى:** رفض أي ملف يقل عن 64 بايت (حجم ترويسة `Elf64Header`).
2. **فحص السحر الصارم:** التحقق من بايتات التوقيع `[0x7F, b'E', b'L', b'F']`.
3. **التنسيق والمعمارية:** التأكد من النمط `ELFCLASS64` (64-bit)، والترميز `ELFDATA2LSB` (Little-Endian)، والمعمارية `EM_X86_64` (0x3E).
4. **أمان المحاذاة (UB-Free):** استخدام `read_unaligned` لقراءة الهياكل بدون أي افتراضات مسبقة لمحاذاة المؤشرات في الذاكرة.
5. **سلامة جدول الترويسات (PH Table Overflow):** فحص ضرب وجمع أبعاد الجدول باستخدام `checked_mul` و `checked_add` لمنع الالتفاف الحسابي.
6. **احتواء جدول الترويسات:** التأكد من أن جدول `Program Headers` يقع بالكامل داخل نطاق بايتات الملف.
7. **علاقة أحجام المقاطع:** التحقق من أن حجم البيانات في الملف لا يتجاوز حجمها في الذاكرة (`filesz <= memsz`)؛ الفائض يمثل قطاع المتغيرات غير المهيأة (BSS) ويُصفّر لاحقاً.
8. **سلامة بيانات المقطع في الملف:** التحقق الحسابي من أن `offset + filesz <= data.len()`.
9. **حماية فضاء النواة وعزل العناوين:** التحقق الصارم من أن عنوان المقطع ونهايته يقعان كلياً داخل حدود فضاء المستخدم المسموحة:
   $$vaddr \ge valid\_start \quad \land \quad vaddr + memsz \le valid\_end$$
   مما يمنع أي ملف تنفيذي خبيث من محاولة حجز مساحات في فضاء النواة العالي.
10. **حماية مسبح الذاكرة الفيزيائية (PMM Frame Protection):** فرض حد أقصى لحجم المقطع الواحد (`MAX_SEGMENT_SIZE = 16MB`) لمنع برامج فضاء المستخدم من احتكار كافة إطارات الـ PMM.

---

## 🧩 الهياكل البرمجية الأساسية

### 1. مقطع التحميل الفردي ([`LoadSegment`](file:///home/ameen/qtoom/qet4/elf/src/segment.rs#L5)):
يمثل قطعة قابلة للتحميل من نوع `PT_LOAD`:
```rust
pub struct LoadSegment {
    pub vaddr:       u64,  // العنوان الافتراضي لربط المقطع
    pub file_offset: u64,  // إزاحة البيانات في ملف ELF
    pub file_size:   u64,  // حجم البيانات المنسوخة من الملف
    pub mem_size:    u64,  // الحجم الكلي في الذاكرة (الفائض يُصفر كـ BSS)
    pub writable:    bool, // هل المقطع قابل للكتابة؟ (PF_W)
    pub executable:  bool, // هل المقطع قابل للتنفيذ؟ (PF_X)
}
```

### 2. نتيجة التحليل الكاملة ([`ElfInfo`](file:///home/ameen/qtoom/qet4/elf/src/segment.rs#L35)):
```rust
pub struct ElfInfo {
    pub entry_point:   u64,                        // نقطة انطلاق البرنامج (e_entry)
    pub segments:      [LoadSegment; 8],           // مصفوفة ثابتة تسع حتى 8 مقاطع PT_LOAD
    pub segment_count: usize,                      // عدد المقاطع الفعلية
}
```

---

## ⚙️ الواجهة البرمجية (Public API)

```rust
use qet4_elf::{parse_elf64, ElfInfo, ElfError};

// تحديد نطاق فضاء المستخدم المسموح به لهذا التطبيق
let valid_start = 0x0040_0000;      // 4MB
let valid_end   = 0x8000_0000;      // 2GB (أدنى من فضاء النواة العالي)

// تحليل ملف ELF خام
match parse_elf64(raw_elf_bytes, valid_start, valid_end) {
    Ok(info) => {
        println!("نقطة الدخول: {:#x}", info.entry_point);
        for i in 0..info.segment_count {
            let seg = &info.segments[i];
            // حجز الصفحات في VMM ونسخ البيانات
        }
    }
    Err(err) => {
        // رفض البرنامج غير الصالح بأمان تام وبدون هلع
    }
}
```

---

## 🔬 الضمانات الرياضية المثبتة بـ Kani (Formal Proofs 5/5 ✅)

| اسم الإثبات (`Harness`) | الضمان الرياضي الصارم |
| :--- | :--- |
| `proof_magic_rejection` | **حتمية رفض السحر:** يثبت رياضياً أن أي بايتات سحرية لا تطابق `\x7fELF` تُرفض حتماً دون وقوع أي هلع (Panic-Free). |
| `proof_vaddr_containment` | **احتواء العناوين:** يثبت أن أي عنوان مقطع مقبول يقع حصرياً وكلياً داخل النطاق القانوني $[valid\_start, valid\_end)$. |
| `proof_no_kernel_space_violation` | **استحالة انتهاك فضاء النواة:** يثبت رياضياً استحالة قبول أي عنوان يقع في فضاء النواة العالي ($\ge 0xFFFF\_8000\_0000\_0000$) طالما أن $valid\_end = 0x8000\_0000$. |
| `proof_bounds_safety_no_overflow` | **مناعة الالتفاف الحسابي:** يثبت أمان عمليات الجمع الحسابية $vaddr + memsz$ من الالتفاف أو الفيضان الرياضي (Overflow-Free). |
| `proof_bounded_segments` | **محدودية المقاطع:** يثبت ألا يتجاوز عدد المقاطع المستخرجة سعة المصفوفة الثابتة ($\text{count} \le 8$). |

---

## 🧪 اختبارات الوحدة (Unit Tests 14/14 ✅)

1. `test_bad_magic_rejected`: رفض الملفات ذات البايتات السحرية التالفة.
2. `test_reversed_magic_rejected`: رفض السحر المقلوب (مثل `ELF\x7f`).
3. `test_file_too_small`: رفض الملفات المبتورة التي يقل حجمها عن 64 بايت.
4. `test_wrong_architecture_rejected`: رفض ملفات المعماريات الأخرى (مثل ARM64).
5. `test_32bit_rejected`: رفض ملفات ELF بنمط 32-bit.
6. `test_kernel_space_vaddr_rejected`: رفض ملفات تحاول التحميل في فضاء الكرنل.
7. `test_vaddr_before_range_rejected`: رفض العناوين التي تسبق `valid_start`.
8. `test_segment_exceeds_range_rejected`: رفض المقاطع التي تتجاوز نهايتها `valid_end`.
9. `test_integer_overflow_rejected`: رفض محاولات استغلال الالتفاف الحسابي بوضع `p_memsz = u64::MAX`.
10. `test_valid_elf_parsed_correctly`: نجاح تحليل ملف ELF سليم واستخراج بياناته بدقة.
11. `test_two_segments_correct_order`: فحص ملف يحتوي مقطعين (كود قراءة/تنفيذ، وبيانات قراءة/كتابة).
12. `test_filesz_greater_memsz_rejected`: رفض الحالات الشاذة هندسياً حيث `filesz > memsz`.
13. `test_segment_too_large_rejected`: رفض المقاطع الضخمة التي تتجاوز 16MB لحماية الذاكرة.
14. `test_non_pt_load_ignored`: تجاهل المقاطع الإضافية غير القابلة للتحميل (مثل GNU_STACK).

---

## 🚀 كيفية الاختبار والتحقق

```bash
# تشغيل اختبارات الوحدة الـ 14 على الـ Host:
bash elf/test.sh

# تشغيل الإثباتات الرياضية الـ 5 بـ Kani:
bash elf/kani.sh

# حزم المكتبة مع ملف تكامل الكرنل (kernel/elf/mod.rs):
bash elf/pack.sh
```
