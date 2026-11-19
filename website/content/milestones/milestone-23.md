---
id: milestone-23
number: "23"
title: "المرحلة 23: حزمة qet4_sched — مجدول العمليات بـ 16 مستوى أولوية وعزل FXSAVE"
date: "2026-10-25"
time: "03:39 PM"
timezone: "GMT+3"
tag: "core"
tag_label: "المجدول والعمليات"
summary: "فصل منطق الجدولة بـ 16 مستوى أولوية، ودعم عزل سياق FXSAVE بمحاذاة 16 بايت لحماية مسجلات FPU/SSE مع آلة حالات Task State Machine."
---

# 🏆 Milestone: qet4_sched — Pure Scheduler
> **التاريخ:** 2026-10-25 | **المرحلة:** Phase 24

---

## 📌 الهدف

فصل منطق الجدولة (Scheduler Logic)، وآلة حالات المهام (Task FSM)، وهياكل سياق المعالج (CpuContext + FXSAVE) عن تفاصيل Timer IRQ وتبديل السياق في الأسمبلي. تصبح خوارزمية الجدولة قابلة للاختبار والإثبات الرياضي على الـ Host.

---

## 🏗️ الهيكل المُنشأ

```
sched/
├── src/
│   ├── state.rs    ← آلة الحالات الخمس + قواعد الانتقال الصارمة
│   ├── context.rs  ← CpuContext (callee-saved) + FxsaveArea (align=16, 512B)
│   ├── error.rs    ← SchedError (5 أنواع صريحة)
│   ├── policy.rs   ← SchedulerPolicy: 16-priority + Round-Robin (no alloc)
│   ├── table.rs    ← TaskTable: MAX_TASKS=32 + PID تصاعدي + Reaping
│   └── lib.rs      ← pub exports + 15 اختبار + 5 إثباتات Kani
├── SPEC.md
├── test.sh / kani.sh / pack.sh
└── Cargo.toml (zero dependencies)
```

---

## 🔄 آلة الحالات (FSM)

| من ↓ / إلى → | Ready | Running | Blocked | Exited | Dead |
|-------------|-------|---------|---------|--------|------|
| **Ready** | ✗ | ✅ | ✗ | ✗ | ✗ |
| **Running** | ✅ | ✗ | ✅ | ✅ | ✗ |
| **Blocked** | ✅ | ❌ **ممنوع** | ✗ | ✗ | ✗ |
| **Exited** | ✗ | ✗ | ✗ | ✗ | ✅ |
| **Dead** | ❌ | ❌ | ❌ | ❌ | ❌ |

---

## ⚙️ الـ API

```rust
// آلة الحالات
TaskState::transition(self, next) -> Result<TaskState, SchedError>

// جدول العمليات
TaskTable::new() -> TaskTable
table.spawn(priority, rsp, rip) -> Result<(slot, pid), SchedError>
table.set_state(slot, next)     -> Result<(), SchedError>
table.reap_exited()             -> usize

// خوارزمية الجدولة
SchedulerPolicy::pick_next(tasks, current) -> SchedDecision
SchedulerPolicy::highest_ready_priority(tasks) -> Option<u8>

// SchedDecision::RunTask(slot) | SchedDecision::RunIdle
```

---

## 🔑 الضمانات المعمارية

| الضمان | التنفيذ |
|--------|---------|
| `Blocked → Running` **ممنوع** | `transition()` يُرجع Err |
| `Dead` نهائية | لا انتقال من Dead |
| PID تصاعدي لا يتكرر | `next_pid` يزيد دائماً |
| FXSAVE محاذاة 16 بايت | `repr(C, align(16))` |
| مهمة Running واحدة | `running_count() ≤ 1` بعد كل tick |
| Slot 0 = Idle (PID 0) | محجوز دائماً |

---

## 🧪 نتائج الاختبارات

**15/15 unit tests** ✅ — `cargo +nightly-2025-03-02 test`

| الاختبار | |
|----------|-|
| test_valid_transitions | ✅ |
| test_blocked_to_running_forbidden | ✅ |
| test_dead_is_terminal | ✅ |
| test_priority_dominance | ✅ |
| test_round_robin_fairness | ✅ |
| test_idle_when_no_ready | ✅ |
| test_table_full_rejected | ✅ |
| test_pid_monotonic_unique | ✅ |
| test_reaping_exited_tasks | ✅ |
| test_dead_slot_reused | ✅ |
| test_fxsave_alignment | ✅ |
| test_task_fxsave_alignment_in_struct | ✅ |
| test_single_running_invariant | ✅ |
| test_highest_ready_priority | ✅ |
| test_cpu_context_initial_rflags | ✅ |

---

## 🔬 إثباتات Kani (5 إثباتات — `sched/kani.sh`)

| الإثبات | الضمان الرياضي |
|---------|----------------|
| `proof_fsm_blocked_not_running` | `Blocked → Running` يفشل دائماً |
| `proof_priority_dominance` | المجدول لا يختار أولوية أدنى وجود أعلى |
| `proof_single_running` | عدد Running ≤ 1 في أي وقت |
| `proof_fxsave_alignment` | `align_of::<FxsaveArea>() == 16` |
| `proof_table_bounds` | `pick_next` لا تتجاوز `MAX_TASKS` |

---

## ✅ نتيجة البناء

```
Build: ✅ kernel + bootloader + sched
QEMU:  IDT: OK | PMM: OK | VMM: OK | Heap: OK
```

---

## 🚀 كيفية التشغيل

```bash
bash sched/test.sh   # 15 اختبار وحدة
bash sched/kani.sh   # 5 إثباتات Kani (عند الطلب)
bash sched/pack.sh   # تحزيم نظيف
```
