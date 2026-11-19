---
id: milestone-29
number: "29"
title: "المرحلة 29: حزمة qet4_sync — أقفال التزامن SpinlockIrq الخالصة بلا static mut"
date: "2026-10-25"
time: "07:34 PM"
timezone: "GMT+3"
tag: "core"
tag_label: "التزامن الذري"
summary: "استخلاص أقفال SpinlockIrq الذرية في حزمة نقية تمنع السباقات بتعطيل المقاطعات محلياً واستعادتها دون الاعتماد على متغيرات عامة خطرة."
---

# 🏆 Milestone: qet4_sync — Pure Synchronization Primitives
> **التاريخ:** 2026-10-25 | **المرحلة:** Phase 30

---

## 📌 الهدف

استخلاص `SpinlockIrq<T>` من كود الكرنل `static mut` الخطر إلى حزمة نقية قابلة للاختبار والتحقق الرياضي، مع تجريد حفظ حالة المقاطعات بين bare-metal (asm) والـ host (Mock).

---

## 🏗️ الهيكل المُنشأ

```
sync/
├── src/
│   ├── cpu.rs      ← irq_save/irq_restore (bare-metal asm | host mock)
│   ├── spinlock.rs ← SpinlockIrq<T> (AtomicBool + UnsafeCell + lock/try_lock)
│   ├── guard.rs    ← SpinlockIrqGuard (Deref + DerefMut + Drop RAII)
│   └── lib.rs      ← pub exports + 13 اختبار + 5 إثباتات Kani
├── MILESTONE.md
├── test.sh / kani.sh / pack.sh
└── Cargo.toml (zero dependencies)
```

---

## ⚙️ الـ API

```rust
SpinlockIrq::new(val: T)    → SpinlockIrq<T>      // const fn
lock.lock()                  → SpinlockIrqGuard     // يحفظ IF + cli + يدور
lock.try_lock()              → Option<Guard>        // محاولة واحدة بلا دوران
lock.is_locked()             → bool                 // للتشخيص فقط
guard.saved_flags()          → IrqFlags             // قيمة RFLAGS المحفوظة
// Drop → release + irq_restore (تلقائي)
```

---

## 🔒 الضمانات

| | الضمان |
|-|--------|
| S1 | مستحيل حيازة القفل من مسارين في آن واحد |
| S2 | `irq_restore` يُعيد حالة المقاطعات كما كانت قبل `lock()` |
| S3 | `try_lock` حتمية — لا تدور أبداً |
| S4 | `locked` تنتقل بين `false↔true` فقط |
| S5 | `Drop` يُحرر القفل بنسبة 100% |

---

## 🔧 التصميم الذكي

**مشكلة:** `cli` تعليمة مُميزة (Privileged) ممنوعة في Ring 3 Linux user-space.  
**الحل:** `cfg` ذكي — asm فقط على bare-metal (لا OS)، Mock آمن في كل بيئات الاختبار.

---

## 🧪 نتائج الاختبارات — 13/13 ✅

| الاختبار | |
|----------|-|
| test_lock_and_release | ✅ |
| test_data_mutation_through_guard | ✅ |
| test_try_lock_free_lock_succeeds | ✅ |
| test_try_lock_held_lock_returns_none | ✅ |
| test_irq_flags_saved_on_lock | ✅ |
| test_try_lock_restores_flags_on_failure | ✅ |
| test_repeated_lock_unlock_safe | ✅ |
| test_complex_data_mutation | ✅ |
| test_lock_released_after_scope | ✅ |
| test_is_locked_reflects_state | ✅ |
| test_try_lock_after_release_succeeds | ✅ |
| test_two_independent_locks | ✅ |
| test_saved_flags_consistent_during_guard_lifetime | ✅ |

---

## 🔬 إثباتات Kani (5 — `sync/kani.sh`)

| الإثبات | الضمان |
|---------|--------|
| `proof_mutual_exclusion` | مستحيل حيازتان متزامنتان |
| `proof_interrupt_state_restoration` | saved_flags = ما قبل lock |
| `proof_try_lock_determinism` | Some عند الحرية / None عند الحجز |
| `proof_atomic_flag_invariants` | locked ∈ {false, true} فقط |
| `proof_unlock_on_drop` | Drop يُحرر 100% |
