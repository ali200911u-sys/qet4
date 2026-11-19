---
id: milestone-24
number: "24"
title: "المرحلة 24: حزمة qet4_cap — نظام صلاحيات القدرات CSpace-64 بنمط seL4"
date: "2026-10-25"
time: "04:38 PM"
timezone: "GMT+3"
tag: "security"
tag_label: "نظام القدرات والأمان"
summary: "بناء نظام قدرات نقي بالكامل CSpace-64 مستوحى من فلسفة seL4، يفرض على كل تطبيق مساحة مستخدم العمل داخل سجن صلاحيات محكم."
---

# 🏆 Milestone: qet4_cap — Pure Capability System
> **التاريخ:** 2026-10-25 | **المرحلة:** Phase 25

---

## 📌 الهدف

بناء نظام قدرات (seL4-style Capability System) نقي بالكامل (`no_std`, `zero-alloc`) يجعل كل عملية Ring 3 تعيش داخل **سجن صلاحيات صريح** — لا تملك أي قدرة إلا ما مُنح لها صراحةً من النواة.

---

## 🏗️ الهيكل المُنشأ

```
cap/
├── src/
│   ├── types.rs    ← CapType (6 أنواع) + Rights (3 بتات) + Capability + derive()
│   ├── error.rs    ← CapError (5 أنواع صريحة)
│   ├── cspace.rs   ← CSpace [Option<Cap>;64] + grant/lookup/lookup_target/revoke/derive
│   └── lib.rs      ← pub exports + 13 اختبار + 5 إثباتات Kani
├── SPEC.md
├── MILESTONE.md
├── test.sh / kani.sh / pack.sh
└── Cargo.toml (zero dependencies)
```

---

## ⚙️ الـ API الكامل

```rust
// إنشاء
CSpace::empty()                              -> CSpace
Capability::new(cap_type, target, rights)   -> Capability

// عمليات CSpace
cs.grant(cap)                               -> Result<usize, CapError>
cs.lookup(cap_type, required_rights)        -> Result<&Capability, CapError>
cs.lookup_target(cap_type, target, rights)  -> Result<&Capability, CapError>
cs.revoke(cap_type, target)                 -> Result<(), CapError>
cs.derive(cap_type, target, new_rights)     -> Result<Capability, CapError>

// إحصاء
cs.used_count() / cs.free_count() / cs.is_empty() / cs.is_full()
```

---

## 🔑 الميزة الأمنية: Right Attenuation

```
منح RW → اشتقاق READ فقط → ✅
منح READ → اشتقاق WRITE → ❌ EscalationAttempt
```

لا عملية يمكنها منح لعملية أخرى حقوقاً تفوق ما تملكه هي.

---

## 🔒 الضمانات الرياضية (5 Invariants)

| | الضمان | النتيجة |
|-|--------|---------|
| I1 | حتمية السحب | `revoke → lookup_target = Err` |
| I2 | صيانة الحقوق | `lookup ⟹ rights & req == req` |
| I3 | لا تصعيد | `derive(new) ⟹ new ⊆ original` |
| I4 | عزل الأهداف | `grant(A) ↛ access(B)` |
| I5 | سلامة الحدود | `used ≤ 64` دائماً |

---

## 🧪 نتائج الاختبارات

**13/13 unit tests** ✅ — `cargo +nightly-2025-03-02 test`

| الاختبار | |
|----------|-|
| test_empty_cspace | ✅ |
| test_grant_stores_in_first_slot | ✅ |
| test_grant_full_rejected | ✅ |
| test_lookup_success | ✅ |
| test_lookup_insufficient_rights | ✅ |
| test_lookup_target_success | ✅ |
| test_lookup_target_mismatch | ✅ |
| test_revoke_clears_slot | ✅ |
| test_multiple_targets_same_type | ✅ |
| test_slot_reuse_after_revoke | ✅ |
| test_right_attenuation | ✅ |
| test_slot_counting | ✅ |
| test_cspace_isolation | ✅ |

---

## 🔬 إثباتات Kani (5 — `cap/kani.sh`)

| الإثبات | الضمان |
|---------|--------|
| `proof_revocation_determinism` | revoke → lookup يفشل |
| `proof_rights_containment` | الحقوق المطلوبة ⊆ الممنوحة |
| `proof_no_privilege_escalation` | derive لا يُضيف بتات جديدة |
| `proof_target_isolation` | صلاحية A لا تصل لـ B |
| `proof_cspace_capacity_safety` | used ≤ CSPACE_SIZE دائماً |

---

## 🚀 كيفية التشغيل

```bash
bash cap/test.sh   # 13 اختبار وحدة
bash cap/kani.sh   # 5 إثباتات Kani (عند الطلب)
bash cap/pack.sh   # تحزيم مع kernel/cap/mod.rs
```
