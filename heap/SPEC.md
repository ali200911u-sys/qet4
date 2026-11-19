# مواصفات وضمانات مخصص الكومة النقي
# qet4_heap — Formal Specification & Guarantees
# ================================================

## الضمانات الرياضية (Invariants)

| # | الضمان | الوصف |
|---|--------|--------|
| I1 | **عدم التداخل** | لا يوجد بايت واحد مشترك بين كتلتين مخصصتين في نفس الوقت |
| I2 | **صيانة المحاذاة** | كل مؤشر مُرجَع `ptr` يحقق `ptr % align == 0` |
| I3 | **بقاء الذاكرة** | `free_before == free_after` بعد كل دورة alloc+dealloc ناجحة |
| I4 | **كمال الدمج** | dealloc لكتلتين متجاورتين ينتج `free_bytes == free_start` |
| I5 | **صمام التسريب** | الحشو (pad) يُسترجع بنسبة 100% — لا بايت مفقود |

## هيكل الكتلة المخصصة

```
┌─────────────────────────────────┐  ← block_start (cur_free_node)
│  [padding: 0..N bytes]          │  ← حشو لتحقيق المحاذاة
├─────────────────────────────────┤  ← header_addr = data_start - HEADER_SIZE
│  BlockHeader (16 bytes)         │
│    size:  usize  (8B)           │  ← الحجم الكلي المخصص (شامل الحشو والترويسة)
│    magic: u32    (4B) = HEAP    │  ← صمام اكتشاف التلف
│    pad:   u32    (4B)           │  ← إزاحة الحشو لاسترجاع block_start
├─────────────────────────────────┤  ← data_start (المؤشر المُرجَع للمستخدم)
│  [user data: size bytes]        │
└─────────────────────────────────┘  ← data_start + size

total_needed = align_up(HEADER_SIZE + pad + size, align_of::<FreeNode>())
```

## خوارزمية الدمج ثنائي الاتجاه

عند `dealloc(ptr)`:
1. قراءة `header.pad` ← يعطي `block_start = header_addr - pad`
2. إدراج `[block_start, block_start + header.size)` في القائمة المرتبة
3. دمج مع الجار الأيسر إذا `prev_end == block_start`
4. دمج مع الجار الأيمن إذا `block_end == cur_start`
5. النتيجة: كتلة واحدة دائماً — لا تفتت

## مصفوفة الأخطاء

| الخطأ | السبب |
|-------|-------|
| `OutOfMemory` | لا توجد كتلة بالحجم المطلوب |
| `InvalidSize` | حجم صفر أو أكبر من السعة الكلية |
| `InvalidAlignment` | المحاذاة ليست من قوى العدد 2 |
| `CorruptHeader` | magic ≠ HEAP — تلف الذاكرة |
| `NotInitialized` | استدعاء alloc/dealloc قبل init |

## نتائج الاختبارات

- 🧪 **13/13** اختبار وحدة على الـ host — جميعها PASS
- ✅ **QEMU 512MB**: `IDT: OK | PMM: OK | VMM: OK | Heap: OK`
- 📅 التاريخ: 2026-10-25
