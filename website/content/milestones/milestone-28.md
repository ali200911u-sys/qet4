---
id: milestone-28
number: "28"
title: "المرحلة 28: حزمة qet4_irq — جدول مقاطعات العتاد وتوجيهها لمساحة المستخدم"
date: "2026-10-25"
time: "06:46 PM"
timezone: "GMT+3"
tag: "core"
tag_label: "مقاطعات العتاد"
summary: "استخلاص جدول توجيه المقاطعات من كود النواة الخطر إلى كائن IrqTable نقي بلا متغيرات عامة وبلا تخصيص ديناميكي مع حماية IRQ 0."
---

# 🏆 Milestone: qet4_irq — Pure IRQ Table
> **التاريخ:** 2026-10-25 | **المرحلة:** Phase 29

---

## 📌 الهدف

استخلاص جدول توجيه المقاطعات من `static mut IRQ_TABLE` الخطر في الكرنل إلى كائن `IrqTable` نقي بلا `static` وبلا `alloc`، يُغلّفه الكرنل داخل `SpinlockIrq<IrqTable>` للحماية من التزامن.

---

## 🏗️ الهيكل المُنشأ

```
irq/
├── src/
│   ├── error.rs  ← IrqError (4 أنواع صريحة)
│   ├── entry.rs  ← IrqEntry (slot, signal_bit, is_registered, is_masked)
│   ├── table.rs  ← IrqTable [IrqEntry;16] + كل العمليات
│   └── lib.rs    ← pub exports + 13 اختبار + 5 إثباتات Kani
├── MILESTONE.md
├── test.sh / kani.sh / pack.sh
└── Cargo.toml (zero dependencies)
```

---

## ⚙️ الـ API

```rust
IrqTable::empty()                          -> IrqTable
table.register(irq, slot, signal_bit)      -> Result<(), IrqError>
table.unregister_slot(slot)                -> UnregisterResult  // قائمة للحظر العتادي
table.on_interrupt(irq)                    -> Result<IrqFired, IrqError>
table.ack(irq)                             -> Result<(), IrqError>
table.is_registered(irq) / is_masked(irq) -> bool
```

---

## 🔒 الضمانات الأمنية

| | الضمان |
|-|--------|
| I1 | `IRQ 0` لا يُسجَّل أبداً لأي عملية مستخدم |
| I2 | المؤشرات دائماً داخل `[0, 15]` |
| I3 | `unregister_slot` يُزيل كل مداخل العملية |
| I4 | `on_interrupt` → mask | `ack` → unmask (حتمي) |
| I5 | تعديل IRQ A لا يغير IRQ B |

---

## 🧪 نتائج الاختبارات — 13/13 ✅

| الاختبار | |
|----------|-|
| test_timer_irq_strictly_rejected | ✅ |
| test_out_of_bounds_irq_rejected | ✅ |
| test_zero_signal_bit_rejected | ✅ |
| test_full_irq_lifecycle | ✅ |
| test_unregister_slot_clears_all | ✅ |
| test_irq_channel_isolation | ✅ |
| test_ack_unregistered_rejected | ✅ |
| test_on_interrupt_unregistered_rejected | ✅ |
| test_on_interrupt_out_of_bounds | ✅ |
| test_reregister_irq_updates_entry | ✅ |
| test_empty_table_all_unregistered | ✅ |
| test_unregister_only_affects_target_slot | ✅ |
| test_repeated_interrupt_ack_cycle | ✅ |

---

## 🔬 إثباتات Kani (5 — `irq/kani.sh`)

| الإثبات | الضمان |
|---------|--------|
| `proof_timer_irq_strictly_protected` | IRQ 0 مستحيل تسجيله |
| `proof_irq_index_bounds` | مؤشرات دائماً ∈ [0,15] |
| `proof_unregister_cleanup` | لا مدخل نشط يبقى بعد unregister |
| `proof_mask_unmask_cycle` | on_interrupt→mask, ack→unmask حتمي |
| `proof_irq_channel_isolation` | تعديل A لا يغير B |

---

## 🚀 الاستخدام

```bash
bash irq/test.sh   # 13 اختبار وحدة
bash irq/kani.sh   # 5 إثباتات Kani
bash irq/pack.sh   # تحزيم مع kernel/irq/mod.rs
```
