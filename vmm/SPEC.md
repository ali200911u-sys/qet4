# مواصفات وضمانات مدير الذاكرة الافتراضية النقي
# qet4_vmm — Formal Specification & Invariants
# ================================================

## البنية المعمارية — 4-Level Paging x86_64

```
العنوان الافتراضي 48-bit:
63..48   47..39    38..30    29..21    20..12    11..0
[sign]   [PML4]    [PDP ]    [PD  ]    [PT  ]    [Offset]
 16bit    9bit      9bit      9bit      9bit      12bit

CR3 → PML4[pml4_idx] → PDP[pdp_idx] → PD[pd_idx] → PT[pt_idx] → frame + offset
```

## القانون الكانوني (Canonical Addresses)

| النطاق | النوع |
|--------|-------|
| `0x0000_0000_0000_0000` — `0x0000_7FFF_FFFF_FFFF` | User space (canonical) |
| `0x0000_8000_0000_0000` — `0xFFFF_7FFF_FFFF_FFFF` | Non-canonical → #GP |
| `0xFFFF_8000_0000_0000` — `0xFFFF_FFFF_FFFF_FFFF` | Kernel space (canonical) |

## هيكل PageTableEntry (64-bit)

| البتات | المعنى |
|--------|--------|
| `0` PRESENT | الصفحة موجودة في RAM |
| `1` WRITABLE | قابلة للكتابة |
| `2` USER | Ring 3 مصرح |
| `3` WRITE_THROUGH | سياسة الكاش |
| `4` CACHE_DISABLE | تعطيل الكاش (MMIO) |
| `5` ACCESSED | يضبطه CPU |
| `6` DIRTY | يضبطه CPU |
| `7` HUGE | صفحة 2MB/1GB |
| `12..51` | العنوان الفيزيائي (محاذى 4KB) |
| `63` NO_EXEC | منع التنفيذ (NX) |

## الضمانات الرياضية (Invariants)

| # | الضمان | الوصف |
|---|--------|--------|
| I1 | **الحفاظ على الإزاحة** | `translate(map(V, P)) & 0xFFF == V & 0xFFF` |
| I2 | **الكانونية** | `assemble(split(V)) == V` لأي عنوان كانوني |
| I3 | **سلامة الأقنعة** | الأعلام لا تشوّه العنوان في bits[12..51] |
| I4 | **عزل الصلاحيات** | إدخال بدون USER لا يُقرأ كـ user-accessible |
| I5 | **فك الربط الآمن** | `unmap(V)` → `translate(V) == None` |

## القاعدة الذهبية: تصفير الجداول الجديدة

**أي إطار يُخصص لجدول وسيط يجب تصفيره فوراً.**
بدون `zero_frame()`: الإدخالات القديمة مع PRESENT=1 تسبب corruption صامت.

## مصفوفة الأخطاء

| VmmError | السبب |
|----------|-------|
| `NonCanonical` | عنوان افتراضي يكسر قاعدة امتداد الإشارة |
| `NotAligned` | عنوان غير محاذٍ لـ 4KB |
| `AlreadyMapped` | double-map بدون unmap أولاً |
| `OutOfFrames` | PMM نفد — لا إطارات للجداول الوسيطة |
| `NotMapped` | unmap/translate على صفحة غير موجودة |
| `InvalidUserPtr` | مؤشر يتجاوز USER_CANONICAL_MAX أو overflow |

## نتائج الاختبارات

- 🧪 **16/16** اختبار وحدة — جميعها PASS
- ✅ **QEMU**: `IDT: OK | PMM: OK | VMM: OK | Heap: OK`
- 📅 التاريخ: 2026-10-25
