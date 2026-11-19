# ⏱️ `qet4_sched` — مجدول العمليات النقي (Pure Process Scheduler)

> **المسار:** `sched/`  
> **النوع:** مكتبة مجردة تماماً (`#![no_std]`)  
> **الترخيص:** LicenseRef-Custom (Qet4 Custom License)  
> **الاعتماديات الخارجية:** صفر (`[dependencies]` فارغة)  
> **الخوارزمية:** جدولة هجينة بـ 16 مستوى أولوية مع التناوب الدائري (Round-Robin) داخل كل مستوى ومحاذاة 16-byte لسياق الـ FXSAVE  

---

## 📌 نبذة عامة والوظيفة الهندسية (Overview & Architectural Role)

حزمة `qet4_sched` هي **العقل المدبر لتوزيع وقت المعالج** في نظام Qet4 Microkernel.

تتولى الحزمة:
1. **آلة حالات المهام (Task FSM):** إدارة دورة حياة العمليات بدقة متناهية ومنع الانتقالات غير الشرعية.
2. **سياسة الجدولة (Scheduler Policy):** خوارزمية هجينة تجمع بين تفوق الأولوية (Priority Dominance) والتوزيع العادل التناوبي (Round-Robin) بدون أي تخصيص ديناميكي (Zero-Alloc).
3. **حفظ واستعادة سياق المعالج (Context & FXSAVE):** حفظ سجلات المعالج المحفوظة (Callee-Saved Registers) وحالة وحدات الحساب العائم (FPU/SSE) بضمان محاذاة 16 بايت الصارمة لمعمارية x86_64.

تم فصل هذا المحرك النقي تماماً عن مقاطعات المؤقت (Timer IRQ) وأكواد الأسمبلي المباشرة، مما جعله قابلاً للاختبار الكامل والإثبات الرياضي الرسمي عبر **Kani**.

```mermaid
flowchart TD
    subgraph FSM["آلة حالات العمليات (Task FSM)"]
        READY["Ready\n(جاهزة للتشغيل)"] -->|اختيار المجدول| RUNNING["Running\n(قيد التنفيذ على المعالج)"]
        RUNNING -->|انتهاء شريحة الوقت| READY
        RUNNING -->|انتظار رسالة IPC أو عتاد| BLOCKED["Blocked\n(معلقة)"]
        BLOCKED -->|وصول الحدث| READY
        RUNNING -->|إنهاء التنفيذ| EXITED["Exited\n(منتهية)"]
        EXITED -->|تنظيف الموارد reap| DEAD["Dead\n(ميتة - خانة فارغة)"]
        DEAD -->|إعادة استخدام الخانة| READY
    end

    subgraph Policy["سياسة الجدولة الهجينة (Hybrid Policy)"]
        SCAN["فحص مستويات الأولوية (0 إلى 15)\n0 = أعلى (Realtime/Kernel)\n8 = افتراضي\n15 = خلفية/Idle"]
        RR["تطبيق Round-Robin داخل أعلى مستوى متاح"]
        DECIDE{"هل توجد مهام جاهزة؟"}
        RUN_T["SchedDecision::RunTask(slot)"]
        RUN_I["SchedDecision::RunIdle\n(مهمة الخمول PID 0)"]

        SCAN --> DECIDE
        DECIDE -->|نعم| RR --> RUN_T
        DECIDE -->|لا| RUN_I
    end
```

---

## 🔄 آلة الحالات وقواعد الانتقال الصارمة (`TaskFSM`)

تتبع الحزمة مصفوفة انتقالات قطعية تمنع أي حالة شاذة:

| من ↓ / إلى → | Ready | Running | Blocked | Exited | Dead |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **Ready** | ✗ | ✅ **اختيار المجدول** | ✗ | ✗ | ✗ |
| **Running** | ✅ **انتهاء الوقت** | ✗ | ✅ **انتظار حدث** | ✅ **انتهاء التنفيذ** | ✗ |
| **Blocked** | ✅ **فك التعليق** | ❌ **محظور قطعياً** | ✗ | ✗ | ✗ |
| **Exited** | ✗ | ✗ | ✗ | ✗ | ✅ **تنظيف (Reap)** |
| **Dead** | ❌ **مستحيل** | ❌ **مستحيل** | ❌ **مستحيل** | ❌ **مستحيل** | ❌ **مستحيل** |

### القواعد الصارمة:
* **حظر `Blocked ➔ Running` المباشر:** يستحيل رياضياً أن تقفز مهمة معلقة لتملك المعالج مباشرة؛ يجب أن تعبر أولاً بحالة `Ready` لتدخل طابور الجدولة العادل.
* **نهائية `Dead` (No Resurrection):** لا يمكن إعادة إحياء أي مهمة ميتة؛ فقط تُعاد تهيئة الخانة لمهمة جديدة بـ PID تصاعدي جديد تماماً.

---

## 🧩 سياق المعالج وحماية الـ FXSAVE (`context.rs`)

### 1. سياق سجلات المعالج ([`CpuContext`](file:///home/ameen/qtoom/qet4/sched/src/context.rs#L14)):
يخزن السجلات المحفوظة الخاصة بالمستدعي (Callee-Saved Registers) المتوافقة مع معيار System V AMD64 ABI بالترتيب الحرفي الذي يعتمده ملف التجميع [`context_switch.asm`](file:///home/ameen/qtoom/qet4/boot/x86_64/context_switch.asm):
```rust
#[repr(C)]
pub struct CpuContext {
    pub r15:    u64,
    pub r14:    u64,
    pub r13:    u64,
    pub r12:    u64,
    pub rbx:    u64,
    pub rbp:    u64,
    pub rsp:    u64,  // مؤشر مكدس النواة
    pub rflags: u64,  // أعلام المعالج (IF=1 إلزامي لتمكين المقاطعات)
    pub rip:    u64,  // عنوان العودة للتنفيذ
}
```

### 2. منطقة حفظ العتاد العائم ([`FxsaveArea`](file:///home/ameen/qtoom/qet4/sched/src/context.rs#L54)):
* بحجم **512 بايت بالضبط** ومحاذاة **16 بايت إجبارية** (`#[repr(C, align(16))]`).
* تحفظ سجلات `XMM0-XMM15`, `MXCSR`, و `x87 FPU`.
* **الضمان الحرج:** تنفيذ تعليمة `fxsave` أو `fxrstor` على عنوان غير محاذٍ لـ 16 بايت يولد استثناء المعالج القاتل `#GP`. تضمن المكتبة هذه المحاذاة وقت الترجمة ووقت التشغيل بنسبة 100%.

---

## 🗄️ جدول العمليات وإدارة الهوية (`TaskTable`)

* **السعة الثابتة (`MAX_TASKS = 32`):** مصفوفة ثابتة مسبقة الحجز بدون تخصيص ديناميكي (Zero-Alloc).
* **مهمة الخمول المحجوزة (`PID 0` / `Slot 0`):** مخصصة لمهمة الـ Idle ولا تنافسها أي عملية أخرى.
* **توليد المعرفات التصاعدي (`Monotonic Unique PID`):** يبدأ من 1 ويزيد تصاعدياً باستمرار؛ حتى لو حُرِّرت الخانة وماتت العملية، تأخذ العملية الجديدة PID فريداً تماماً يمنع تداخل الإشارات ومقاطعات الشبح.
* **صيانة المهمة الوحيدة قيد التشغيل (`Single Running Invariant`):** يضمن الجدول ألا تتجاوز العمليات في حالة `Running` عملية واحدة فقط في أي لحظة زمنية (`running_count() <= 1`).

---

## ⚙️ الواجهة البرمجية (Public API)

```rust
// تهيئة جدول العمليات وحجز مهمة الخمول
let mut table = TaskTable::new();
table.init_idle();

// إطلاق عملية جديدة في الجدول
let (slot, pid) = table.spawn(priority, rsp, rip)?;

// تغيير حالة عملية وفق آلة الحالات
table.set_state(slot, TaskState::Running)?;

// تنظيف العمليات المنتهية (Exited -> Dead) لتحرير الخانات
let reaped_count = table.reap_exited();

// اتخاذ قرار الجدولة التالي عبر السياسة الهجينة
let mut policy = SchedulerPolicy::new();
let decision = policy.pick_next(table.slots(), table.current());

match decision {
    SchedDecision::RunTask(next_slot) => { /* تبديل السياق */ }
    SchedDecision::RunIdle => { /* تشغيل مهمة الخمول */ }
}
```

---

## 🔬 الضمانات الرياضية المثبتة بـ Kani (Formal Proofs 5/5 ✅)

| اسم الإثبات (`Harness`) | الضمان الرياضي الصارم |
| :--- | :--- |
| `proof_fsm_blocked_not_running` | **حتمية آلة الحالات:** يثبت رياضياً استحالة تحول أي مهمة معلقة `Blocked` إلى `Running` مباشرة بدون العبور بحالة `Ready`. |
| `proof_priority_dominance` | **سيادة الأولوية:** يثبت أن المجدول يستحيل أن يختار مهمة ذات أولوية منخفضة طالما توجد أي مهمة ذات أولوية أعلى منها في حالة `Ready`. |
| `proof_single_running` | **انعدام التداخل:** يثبت ألا يتجاوز عدد المهام قيد التشغيل في المعالج مهمة واحدة كحد أقصى في أي لحظة زمنية ($\text{Running Tasks} \le 1$). |
| `proof_fxsave_alignment` | **محاذاة FXSAVE الصارمة:** يثبت وقت الترجمة ووقت التشغيل أن حجم `FxsaveArea` يساوي 512 بايت ومحاذاتها 16 بايت دائماً لمنع استثناء `#GP`. |
| `proof_table_bounds` | **أمان حدود الجدول:** يثبت أن كل قرار يصدر عن `pick_next` يقع حتماً داخل نطاق المصفوفة المسموح ($0 \le \text{slot} < 32$). |

---

## 🧪 اختبارات الوحدة (Unit Tests 15/15 ✅)

1. `test_valid_transitions`: فحص كافة الانتقالات الشرعية المسموحة في دورة حياة المهمة.
2. `test_blocked_to_running_forbidden`: التأكد من فشل القفز المباشر من Blocked إلى Running.
3. `test_dead_is_terminal`: التحقق من أن حالة Dead نهائية وغير قابلة للانتقال.
4. `test_priority_dominance`: التأكد من اختيار الأولوية الأعلى (الرقم الأقل) دائماً.
5. `test_round_robin_fairness`: التحقق من التناوب الدوري العادل بين العمليات ذات الأولوية المتساوية.
6. `test_idle_when_no_ready`: الرجوع لـ RunIdle فور خلو الجدول من أي مهام جاهزة.
7. `test_table_full_rejected`: رفض إنشاء أكثر من 31 عملية إضافية وإرجاع `TableFull`.
8. `test_pid_monotonic_unique`: التحقق من تصاعدية وتفرد الـ PIDs وعدم تكرارها.
9. `test_reaping_exited_tasks`: تحويل العمليات المنتهية من Exited إلى Dead واستعادة عددها.
10. `test_dead_slot_reused`: التحقق من إمكانية استخدام الخانات الميتة لإطلاق عمليات جديدة.
11. `test_fxsave_alignment`: فحص محاذاة 16 بايت وحجم 512 بايت لمنطقة FXSAVE.
12. `test_task_fxsave_alignment_in_struct`: التأكد من بقاء محاذاة FXSAVE سليمة داخل هيكل `Task`.
13. `test_single_running_invariant`: فحص الحفاظ على مهمة واحدة قيد التشغيل.
14. `test_highest_ready_priority`: التحقق من استخراج أعلى أولوية جاهزة بدقة.
15. `test_cpu_context_initial_rflags`: التأكد من تفعيل علم المقاطعات (`IF=1`) في سياق المعالج الابتدائي.

---

## 🚀 كيفية الاختبار والتحقق

```bash
# تشغيل اختبارات الوحدة الـ 15 على الـ Host:
bash sched/test.sh

# تشغيل الإثباتات الرياضية الـ 5 بـ Kani:
bash sched/kani.sh

# حزم المكتبة مع ملفات تكامل الكرنل (kernel/sched/mod.rs & boot/context_switch.asm):
bash sched/pack.sh
```
