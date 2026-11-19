# تقرير المراجعة الشاملة لنواة Qet4 / Tamra OS (الدفعة 39: المشاكل #190 إلى #194)

تاريخ المراجعة: 2026-11-16  
المعيار: seL4 / Linux Kernel Hardening Standards (Comparative Microkernel Flaw Analysis)

---

## مشكلة #190: تسميم العملية العميل عبر وسم `expected_reply_from` أحادي الاتجاه من الخادم وتجميد اتصالات RPC متعددة الخوادم (Client Poisoning & Multi-Server RPC Deadlock)

- **الموقع:** [`core/src/syscall/ipc.rs:218-228`](file:///home/ameen/qtoom/qet4/core/src/syscall/ipc.rs#L218-L228) و[`core/src/syscall/ipc.rs:274-288`](file:///home/ameen/qtoom/qet4/core/src/syscall/ipc.rs#L274-L288)
- **التصنيف:** IPC Protocol Design Flaw / Capability Inversion / Permanent Client Deadlock
- **الخطورة:** Critical (CVSS:3.1/AV:L/AC:L/PR:N/UI:N/S:C/C:N/I:N/A:H - 8.2)
- **المرجع التاريخي:** نموذج كائنات الرد (One-Shot Reply Capabilities) في نظام seL4 ونظام Mach IPC؛ حيث ينشئ **العميل حصراً** قدرة الرد عند إرسال طلب استدعاء متزامن (`seL4_Call`) وتستهلكها النواة فور تسليم الرد، ولا يحق للخادم المستلم بأي حال من الأحوال فرض أو تعديل حالة انتظار الرد للعميل من جانب واحد.

### الوصف الفني المفصل
في [`core/src/syscall/ipc.rs`](file:///home/ameen/qtoom/qet4/core/src/syscall/ipc.rs#L218-L228)، عند استلام خادم لرسالة عبر `sys_recv2`، يقوم الكرنل بوسم خانة العميل المرسل بالسطر التالي:
```rust
if client.expected_reply_from == usize::MAX {
    client.expected_reply_from = my_slot;
}
```
وفي نداء الرد [`sys_reply`](file:///home/ameen/qtoom/qet4/core/src/syscall/ipc.rs#L282)، يتحقق الكرنل من أن المرسل يطابق الخانة المتوقعة:
```rust
t.expected_reply_from == caller_slot
```
ولا يمسح هذه القيمة (`client.expected_reply_from = usize::MAX`) إلا بعد إرسال ناجح عبر `sys_reply` (السطر 316).

تكمن الكارثة التصميمية في السيناريو التالي:
1. **الرسائل أحادية الاتجاه (One-Way Notifications):** يقوم العميل C بإرسال رسالة إشعار عادية (One-way) أو تسجيل في خدمة إلى الخادم S1 عبر `sys_send`. العميل C لا ينتظر رداً ولا يطلب رداً.
2. يستقبل الخادم S1 الرسالة عبر `sys_recv2`. يرى الكرنل أن `client.expected_reply_from == usize::MAX`، فيقوم بختم خانة العميل قسراً: `client.expected_reply_from = S1`!
3. نظراً لأن الرسالة كانت إشعاراً عادياً، فإن الخادم S1 **لن يستدعي `sys_reply` أبداً**!
4. تظل خانة العميل C مسمومة ومحجوزة بـ `expected_reply_from = S1` إلى الأبد!
5. لاحقاً، يحتاج العميل C إلى إرسال طلب RPC فعلي إلى خادم آخر S2 (مثل خادم الذاكرة أو نظام الملفات):
   - يرسل C الطلب إلى S2.
   - يستقبل S2 الطلب عبر `sys_recv2`. يفحص الكرنل: يجد أن `client.expected_reply_from` مشغولة بالفعل بـ S1، فلا يستطيع S2 تسجيل نفسه (إصلاح P172 يمنع الكتابة فوق S1).
   - يعالج S2 الطلب ويستدعي `sys_reply(client, ...)` لإرجاع النتيجة.
   - يرفض الكرنل نداء `sys_reply` بالسطر 287 (`!reply_authorized -> u64::MAX - 2`) لأن الخادم المستدعي هو S2 بينما العميل مسجل باسم S1!
6. يعجز S2 عن الرد على العميل، ويسقط العميل C في تجمّد دائم (Permanent RPC Deadlock) بانتظار رد لن يصل أبداً!

### دليل الكود (Code Evidence)
```rust
// core/src/syscall/ipc.rs:223-227 (sys_recv2)
// ⚠️ الخادم هو الذي يفرض هويته على العميل، حتى لو لم يطلب العميل رداً!
if client.expected_reply_from == usize::MAX {
    client.expected_reply_from = my_slot;
}

// core/src/syscall/ipc.rs:276-287 (sys_reply)
let reply_authorized = unsafe {
    // ⚠️ يرفض الرد إذا لم يكن caller_slot يطابق الختم القديم!
    t.expected_reply_from == caller_slot
};
if !reply_authorized { return u64::MAX - 2; }
```

### سيناريو الكارثة (Disaster Scenario)
تطبيق عميل يرسل سجل أحداث (Log Entry) إلى خدمة التسجيل (Logging Server). تقرأ خدمة التسجيل الرسالة عبر `sys_recv2` ولا ترد عليها. بعد ثانية، يحاول التطبيق فتح ملف عبر خادم الملفات (VFS Server) باستخدام استدعاء RPC متزامن. يستلم خادم الملفات الطلب، ويجهز النتيجة، ويستدعي `sys_reply`. ترفض النواة تسليم الرد لخادم الملفات لأن العميل لا يزال مختوماً بخدمة التسجيل! يتجمد التطبيق كلياً ولا يستطيع فتح الملف.

### خطوات العلاج (Remediation Steps)
1. تطبيق نموذج الـ Call/Reply الصحيح (المطابق لـ seL4): العميل هو من يحدد حاجته لرد عبر نداء نظام صريح مثل `sys_call(dest, ...)` يقوم بتهيئة رمز رد فريد (Reply Token) وربطه بقناة الرد الذرية.
2. عدم السماح لـ `sys_recv2` بتعديل حالة العميل إذا لم يكن العميل قد أرسل الطلب عبر نمط Call صريح ينتظر رداً.

---

## مشكلة #191: سباق التعيين في `sys_wait_signal` بوضع المهمة في حالة `Blocked` قبل التنازل الفعلي عن المعالج يسبب تشغيل نفس المهمة على نواتين في SMP

- **الموقع:** [`core/src/syscall/signal.rs:120-140`](file:///home/ameen/qtoom/qet4/core/src/syscall/signal.rs#L120-L140) و[`core/src/syscall/signal.rs:71-78`](file:///home/ameen/qtoom/qet4/core/src/syscall/signal.rs#L71-L78)
- **التصنيف:** SMP Race Condition / Split-Brain Execution / Multi-Core Stack Corruption
- **الخطورة:** Critical (CVSS:3.1/AV:L/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H - 9.0)
- **المرجع التاريخي:** القواعد الصارمة لإدارة حالات المهام في أنوية SMP (Linux `set_current_state` مقابل `schedule()`، وبروتوكول seL4 الصارم في تبديل الحالات)، حيث يُحظر تماماً وضع المهمة في حالة قابلة للإيقاظ طالما أنها لا تزال تنفذ على عتاد النواة الفيزيائية.

### الوصف الفني المفصل
في [`core/src/syscall/signal.rs`](file:///home/ameen/qtoom/qet4/core/src/syscall/signal.rs#L120-L140)، عندما لا تجد العملية أي إشعارات مطابقة في `sys_wait_signal`، تنفذ الكود التالي:
```rust
120: task.wait_mask = mask;
121: task.state = TaskState::Blocked;
...
140: unsafe { sched::yield_now(); }
```
وفي المقابل، في نداء [`sys_signal`](file:///home/ameen/qtoom/qet4/core/src/syscall/signal.rs#L71-L78)، عندما ترسل عملية إشارة، تنفذ:
```rust
71: if task.state == TaskState::Blocked && (task.wait_mask & bits) != 0 {
72:     task.state = TaskState::Ready;
73:     if crate::arch::x86_64::smp::online_count() > 0 {
74:         crate::arch::x86_64::apic::broadcast_reschedule();
75:     }
76: }
```

تحدث الكارثة التنافسية على المعالجات متعددة الأنوية (SMP) في النافذة الزمنية بين السطرين 121 و 140:
1. العملية T تنفذ على النواة Core 0. في السطر 121، تضع `task.state = TaskState::Blocked`.
2. قبل أن تصل Core 0 إلى السطر 140 (`sched::yield_now()`)، تنفذ Core 1 نداء `sys_signal(T, bits)`.
3. تفحص Core 1 حالة المهمة T: تجد أن `task.state == TaskState::Blocked`.
4. تقوم Core 1 فوراً بتبديل حالة T إلى `task.state = TaskState::Ready`، وتبث مقاطعة IPI لإعادة الجدولة.
5. تستقبل النواة Core 2 مقاطعة الجدولة، وتبحث في جدول العمليات، فتجد المهمة T في حالة `Ready`!
6. تلتقط Core 2 المهمة T، وتضعها في `Running`، وتبدأ بتنفيذها على مكدسها!
7. **النتيجة الكارثية:** النواة Core 0 لا تزال تنفذ على مكدس المهمة T في السطر 139، بينما النواة Core 2 بدأت في نفس اللحظة بالدخول في مكدس نفس المهمة T واستئناف كودها!
8. نواتان فيزيائيتان تكتبان وتدفعان بيانات (`push`/`pop`) في نفس مكدس النواة في آن واحد (Dual-Core Stack Smash)، مما يؤدي فوراً إلى تدمير الـ Frame Pointer وعناوين العودة وانهيار المعالج في Triple Fault أو تصعيد صلاحيات كارثي.

### دليل الكود (Code Evidence)
```rust
// core/src/syscall/signal.rs:121-140 (Core 0)
task.state = TaskState::Blocked; // ⚠️ أصبحت تبدو نائمة بينما هي لا تزال تعمل على المعالج!
// ⚠️ نافذة مكشوفة تمتد لعدة تعليمات واستدعاءات دوال!
unsafe { sched::yield_now(); }

// core/src/syscall/signal.rs:71-76 (Core 1 بالتزامن)
if task.state == TaskState::Blocked ... {
    task.state = TaskState::Ready; // ⚠️ تم إيقاظها فوراً وإرسال IPI لـ Core 2!
    crate::arch::x86_64::apic::broadcast_reschedule();
}
// Core 2 تلتقط المهمة T وتبدأ بتشغيلها بينما Core 0 لا تزال على مكدسها!
```

### سيناريو الكارثة (Disaster Scenario)
خادم قاعدة بيانات أو مشغل عتاد ينتظر مقاطعة عبر `sys_wait_signal`. في لحظة وضع `TaskState::Blocked`، تصل المقاطعة فوراً من مشغل القرص على نواة أخرى. توقظ النواة الثانية الخادم وتلتقطه نواة ثالثة وتبدأ بتشغيل دالة استرجاع البيانات. في نفس اللحظة، تستدعي النواة الأولى `yield_now`، فتقوم النواتان بحفظ واستعادة مسجلات مختلفة في نفس عنوان المكدس `RSP`، وتنهار النواة كلياً بـ General Protection Fault في Ring 0.

### خطوات العلاج (Remediation Steps)
1. عدم تعديل حالة المهمة إلى `Blocked` داخل كود مساحة المستخدم أو النداء المكشوف؛ يجب أن يتم تحويل الحالة تحت مظلة قفل الجدولة الموحد `SCHED_LOCK` كجزء لا يتجزأ من دالة `context_switch`.
2. حظر أي نواة أخرى من التقاط المهمة طالما أن المعالج الحالي لم ينتهِ من حفظ المسجلات ومغادرة مكدس المهمة كلياً (عبر علم `t.cpu_running_on`).

---

## مشكلة #192: التبديل إلى حالة `Ready` خارج قفل الجدولة في `ap_schedule` يُتيح لنواة أخرى سرقة المهمة وسحق المكدس قبل اكتمال `context_switch`

- **الموقع:** [`core/src/sched/mod.rs:894-902`](file:///home/ameen/qtoom/qet4/core/src/sched/mod.rs#L894-L902) و[`core/src/sched/mod.rs:927-932`](file:///home/ameen/qtoom/qet4/core/src/sched/mod.rs#L927-L932)
- **التصنيف:** Scheduler Concurrency Defect / Unsynchronized Task Resumption / Stack Corruption
- **الخطورة:** Critical (CVSS:3.1/AV:L/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H - 9.0)
- **المرجع التاريخي:** مبدأ المزامنة الذرية في مجدولات الأنوية الدقيقة (seL4 Thread State Machine) ومجدول لينكس (`finish_task_switch`) حيث يُمنع منعاً باتاً فك قفل الجدولة أو إتاحة المهمة القديمة للجدولة من قبل نوى أخرى قبل اكتمال تعليمة تبديل المكدس الفعلية.

### الوصف الفني المفصل
في مجدول الأنوية الثانوية [`ap_schedule`](file:///home/ameen/qtoom/qet4/core/src/sched/mod.rs#L890-L933)، يختار المعالج مهمة مرشحة جديدة `candidate`، ثم ينفذ الكود التالي في الأسطر 894-902:
```rust
894: drop(_sched_guard); // تحرير SCHED_LOCK!
895: 
896: // الآن نضع my_current في Ready خارج القفل — النافذة ضيقة (ns) قبل context_switch
897: // والمعالج الحالي سيدخل context_switch فوراً لحفظ RSP وتغيير المكدس.
898: if my_current != 0 {
899:     if let Some(ref mut t) = (*tasks)[my_current] {
900:         if t.state == TaskState::Running { t.state = TaskState::Ready; }
901:     }
902: }
...
932: context_switch(old_rsp_ptr, new_rsp, new_cr3, new_kstack, old_fxsave, new_fxsave);
```

يكشف التعليق البرمجي نفسه عن الثغرة الخطيرة:
اعتقد المطور أن النافذة "ضيقة جداً (بضع نانوثوانٍ)" قبل `context_switch`، متجاهلاً أن المعالجات الحديثة تنفذ مليارات الدورات، وأن النوى الأخرى تجدول المهام بشكل متزامن تماماً!

التسلسل الكارثي للسباق:
1. النواة AP 1 تقوم بتحرير `SCHED_LOCK` في السطر 894.
2. في السطر 900، تضع AP 1 مهمتها السابقة `my_current` في حالة `TaskState::Ready`.
3. لا تزال النواة AP 1 تنفذ التعليمات 905-931: تقوم بتهيئة المسجلات ومكدس النواة `new_kstack` وتهيئة بافر `FXSAVE`. **AP 1 لا تزال تستخدم وتنفذ على مكدس `my_current` ولم تستدعِ `context_switch` بعد!**
4. في هذه اللحظة بالذات، النواة AP 2 أو BSP تدخل في `ap_schedule` أو `tick_inner`، وتكتسب `SCHED_LOCK` بنجاح (لأنه حُرِّر في 894).
5. تبحث AP 2 عن مهمة `Ready`، فترى `my_current` موضوعة في `Ready`!
6. تلتقط AP 2 المهمة `my_current`، وتضعها في `Running`، وتقرأ قيمة `context.rsp` الخاصة بها.
7. **الكارثة المزدوجة:**
   - قيمة `t.context.rsp` لم يتم حفظها بعد لأن AP 1 لم تصل إلى `context_switch` (التي تقوم بحفظ `mov [rdi], rsp` في السطر 43 من `context_switch.asm`)!
   - تقرأ AP 2 مؤشر مكدس قديم أو غير مكتمل، وتبدأ بتنفيذ المهمة.
   - في نفس الوقت، تصل AP 1 أخيراً إلى `context_switch` وتبدأ بدفع مسجلات `push rbx..r15` على نفس المكدس!
8. نواتان تقومان بالتعديل المشترك المتزامن على رأس المكدس نفسه، مما يؤدي إلى تلف فوري للذاكرة وسقوط النظام في Kernel Panic محقق.

### دليل الكود (Code Evidence)
```rust
// core/src/sched/mod.rs:894-902
drop(_sched_guard); // ⚠️ تم التحرير قبل الأوان!
if my_current != 0 {
    if let Some(ref mut t) = (*tasks)[my_current] {
        // ⚠️ الكارثة: أصبحت المهمة معروضة لجميع الأنوية وهي لا تزال تعمل هنا!
        if t.state == TaskState::Running { t.state = TaskState::Ready; }
    }
}
// ⚠️ أسطر 904-931 تنفذ عمليات قراءة وكتابة واستدعاء دوال على مكدس my_current!
// نواتان تعملان على نفس المكدس قبل الوصول للسطر 932!
context_switch(old_rsp_ptr, new_rsp, ...);
```

### سيناريو الكارثة (Disaster Scenario)
على خادم بـ 8 أنوية تجري عمليات تبديل سياق مكثفة بين مهام الشبكة والتخزين. تقوم نواة AP 1 بتبديل المهمة 4 إلى `Ready` خارج القفل. خلال 15 دورة معالج وقبل استدعاء `context_switch`، تلتقط النواة AP 3 المهمة 4. تقرأ AP 3 مؤشر مكدس غير صالح وتفرغ مسجلات تالفة، بينما تدفع AP 1 مسجلاتها في نفس المكدس. يحدث خطأ `#GP(0)` أو `#UD` عتادي فوري في كلا النواتين.

### خطوات العلاج (Remediation Steps)
1. إبقاء المهمة القديمة في حالة `Running` طوال فترة وجود المعالج على مكدسها، وعدم نقلها إلى `Ready` إلا بعد استكمال `context_switch` كلياً (عبر آلية post-switch hook أو حماية المهمة بقفلها الخاص).
2. عدم تحرير `SCHED_LOCK` إلا بعد الانتهاء التام من تبديل المكدس واستقراره في العملية الجديدة.

---

## مشكلة #193: الربط التبادلي $O(N^2)$ لمكدسات النواة عبر فضاءات عناوين جميع العمليات دون تحديث الـ TLB وتسريب الذاكرة بين المهام

- **الموقع:** [`core/src/sched/spawn.rs:126-140`](file:///home/ameen/qtoom/qet4/core/src/sched/spawn.rs#L126-L140) و[`core/src/sched/mod.rs:786-792`](file:///home/ameen/qtoom/qet4/core/src/sched/mod.rs#L786-L792)
- **التصنيف:** Architectural Flaw / Scalability Bottleneck / Memory Isolation Breakdown & Stale TLB Hazard
- **الخطورة:** High (CVSS:3.1/AV:L/AC:L/PR:N/UI:N/S:C/C:H/I:L/A:L - 7.5)
- **المرجع التاريخي:** تصاميم عزل فضاءات العناوين المتقدمة ومبادئ النواة العليا (Higher-Half Kernel Mapping) في seL4 و Linux KPTI (Kernel Page Table Isolation)، ومخاطر تسريب مكدسات النواة عبر هجمات التخمين والذاكرة العابرة (Meltdown / Foreshadow / L1TF).

### الوصف الفني المفصل
نظراً لغياب تصميم النواة في النصف الأعلى من فضاء العناوين (Higher-Half Paging) واحتجاز النواة في النصف السفلي (`0..4GB`)، تواجه النواة معضلة عند تبديل فضاء العناوين (`mov cr3`): إذا لم يكن مكدس النواة مربوطاً في جدول صفحات العملية الجديدة، ينهار المعالج فوراً في Page Fault أثناء التبديل.

للتحايل على هذا، تم وضع الكود التالي في [`core/src/sched/spawn.rs:126-140`](file:///home/ameen/qtoom/qet4/core/src/sched/spawn.rs#L126-L140):
```rust
for s in 0..MAX_TASKS {
    if s == slot { continue; }
    if let Some(ref t) = (*tasks)[s] {
        let ob = KERNEL_STACKS_BASE + (s as u64) * (KERNEL_STACK_SIZE as u64 + 4096);
        for i in 0..KERNEL_STACK_PAGES {
            let phys = (*kphys)[s][i];
            if phys != 0 {
                let _ = vmm::map_page_in(proc_aspace, ob + 4096 + (i as u64 * 4096), phys, vmm::PTE_WRITABLE);
            }
        }
        for i in 0..KERNEL_STACK_PAGES {
            let _ = vmm::map_page_in(t.aspace_root, kstack_base + 4096 + (i as u64 * 4096), (*kphys)[slot][i], vmm::PTE_WRITABLE);
        }
    }
}
```
وفي [`reap_dead_task`](file:///home/ameen/qtoom/qet4/core/src/sched/mod.rs#L786-L792)، يتم تكرار نفس الحلقة لفك الربط من كل جدول صفحات.

العيوب المعمارية والأمنية القاتلة لهذا التصميم:
1. **تعديل جداول صفحات نوى نشطة دون إشعار TLB (Stale TLB Hazard):** تقوم النواة بتعديل جداول صفحات العمليات الأخرى `t.aspace_root` التي قد تكون قيد التشغيل في تلك اللحظة على أنوية ثانوية أخرى، دون إرسال مقاطعة مسح الـ TLB (`broadcast_tlb_flush`)! تظل الأنوية الأخرى تحتفظ بـ TLB قديم، مما يؤدي إلى تصادمات في الذاكرة.
2. **التجاهل الصامت لأخطاء الربط (`let _ = map_page_in(...)`):** إذا فشل ربط المكدس في إحدى العمليات بسبب نفاد إطارات جداول الصفحات، يتم تجاهل الخطأ بصمت. إذا تم التبديل لاحقاً من تلك العملية إلى العملية الجديدة، ينهار المعالج في Ring 0 Page Fault غير معالج.
3. **انهيار الأداء التعقيدي $O(N^2)$ وتجميد الجدولة:** كل عملية جديدة تقوم بتعديل جداول صفحات جميع العمليات الـ 64 في النظام تحت قفل `SCHED_LOCK`، مما يسبب تجميداً ملحوظاً لكل الأنوية أثناء إطلاق أو إنهاء العمليات.
4. **انتهاك العزل الأمني التام (Meltdown / Side-Channel Exposure):** مكدسات النواة الخاصة بجميع العمليات تصبح مرسومة وموجودة داخل فضاء عناوين كل عملية مستخدم عند العنوان `0xA000_0000` (ملاصقة تماماً لـ `USER_SPACE_END`). يتيح هذا لأي تطبيق استغلال الهجمات التخمينية للعتاد (Speculative Execution Attacks) لقراءة محتويات مكدسات النواة لجميع العمليات الأخرى (بما فيها كلمات المرور والمفاتيح المشفرة والمراسلات السرية).

### دليل الكود (Code Evidence)
```rust
// core/src/sched/spawn.rs:133-136
// ⚠️ حلقة O(N^2) تقوم بربط مكدسات جميع العمليات داخل كل عملية!
let _ = vmm::map_page_in(proc_aspace, ob + 4096 + ..., phys, vmm::PTE_WRITABLE);
let _ = vmm::map_page_in(t.aspace_root, kstack_base + ..., (*kphys)[slot][i], vmm::PTE_WRITABLE);
// لا يوجد أي بث لمسح TLB للأنوية النشطة! وأي فشل في تخصيص الجداول يُهمل بصمت!
```

### سيناريو الكارثة (Disaster Scenario)
تطبيق خبيث يعمل في فضاء المستخدم يقوم بتنفيذ هجوم قنوات جانبية من نوع Meltdown/L1TF يستهدف العنوان `0xA000_0000`. نظراً لأن مكدس نواة خادم التشفير أو خادم الأسماء مربوط في نفس فضاء العناوين لجدول صفحات التطبيق الخبيث، يتمكن التطبيق من قراءة بايتات المفاتيح المشفرة من المكدس دون أن يمتلك أي قدرة أو تصريح للوصول إليها.

### خطوات العلاج (Remediation Steps)
1. الانتقال المعماري الجذري إلى **Higher-Half Kernel Mapping** (وضع النواة ومكدساتها في `0xFFFF_8000_0000_0000` فما فوق عبر مدخل PML4 مشترك واحد مثل `PML4[511]`).
2. بمجرد مشاركة مدخل PML4 الأبوي الواحد، تصبح جميع مكدسات النواة متاحة تلقائياً في كل فضاء عناوين دون الحاجة إلى أي ربط تبادلي $O(N^2)$ ودون أي تعديل على جداول صفحات العمليات الأخرى.

---

## مشكلة #194: تسريب خانات العمليات المحجوزة بالـ Sentinel عند فشل التحقق من مقاطع ELF أو تداخل المكدس في `spawn_from_elf`

- **الموقع:** [`core/src/sched/spawn.rs:40-91`](file:///home/ameen/qtoom/qet4/core/src/sched/spawn.rs#L40-L91)
- **التصنيف:** Resource Leak / Task Table Exhaustion / Incomplete Error Unwind
- **الخطورة:** High (CVSS:3.1/AV:L/AC:L/PR:L/UI:N/S:U/C:N/I:N/A:H - 6.5)
- **المرجع التاريخي:** معايير تحرير الموارد في أنظمة التشغيل الصارمة، وقواعد seL4 حيث يُمنع إنشاء أو حجز كائن مهمة (TCB) إلا بعد اكتمال التحقق الرياضي والشامل من جميع المدخلات دون ترك هياكل معلقة في الذاكرة.

### الوصف الفني المفصل
في [`core/src/sched/spawn.rs`](file:///home/ameen/qtoom/qet4/core/src/sched/spawn.rs#L40-L70)، ولمنع سباق الحجز المتزامن بين الأنوية في SMP (إصلاح P137)، تقوم النواة بحجز الخانة الشاغرة فوراً بكائن حارس (Sentinel Object):
```rust
let slot = {
    let _spawn_guard = SPAWN_LOCK.lock();
    let tasks = crate::sched::tasks_ptr();
    let found = (*tasks).iter().position(|t| t.is_none())
        .ok_or("sched: no free task slots")?;
    // حجز الخانة فوراً بـ sentinel:
    (*tasks)[found] = Some(Task {
        pid: 0,
        state: TaskState::Dead,
        ...
    });
    found
};
```

إلا أنه بعد تحرير `SPAWN_LOCK` والخروج من الكتلة، تقوم الدالة بإجراء فحوصات أمان إضافية لملف الـ ELF في الأسطر 72-91:
```rust
let entry_ok = info.segments[..info.segment_count].iter().any(|s| ...);
if !entry_ok {
    return Err("sched: entry point not in executable segment");
}

for seg in &info.segments[..info.segment_count] {
    if seg.vaddr < stack_end && seg_end > stack_base {
        return Err("sched: ELF segment overlaps user stack");
    }
}
```

الثغرة:
إذا فشل أي من الفحصين السابقين (مثلاً: نقطة الدخول غير قابلة للتنفيذ، أو تداخل مقطع ELF مع مكدس المستخدم):
1. تقوم الدالة بالخروج المباشر عبر `return Err(...)`.
2. **لا يتم استدعاء دالة تنظيف أو تفريغ للخانة المحجوزة `(*tasks)[slot] = None`!**
3. تظل الخانة في جدول العمليات تحتوي على `Some(Task { state: TaskState::Dead, pid: 0, parent_pid: 0, ... })`.
4. لأن `pid == 0` و `aspace_root == 0` و `parent_pid == 0`، فإن دالة الحصاد `tick_inner` لا تعتبرها عملية شرعية انتهت، ولا يبحث عنها أي `waitpid`، وتظل الخانة محجوزة ومفقودة تماماً من مصفوفة `TASKS` للأبد.
5. يمكن لأي تطبيق مستخدم غير متميز الصلاحيات يمتلك حق `CapType::Spawn` استدعاء `sys_spawn` وتمرير ملفات ELF بملفات ثنائية غير صالحة 64 مرة فقط، ليقوم بحجز واستنزاف جميع الخانات الـ 64 في النظام، مما يمنع تشغيل أي عملية جديدة في النظام نهائياً (Complete System DoS).

### دليل الكود (Code Evidence)
```rust
// core/src/sched/spawn.rs:40-91
let slot = {
    // ⚠️ يتم حجز الخانة ووضع Some(Task) في tasks[found]
    (*tasks)[found] = Some(Task { pid: 0, state: TaskState::Dead, ... });
    found
};

// ⚠️ فحوصات إضافية بعد الحجز:
if !entry_ok {
    // ⚠️ خروج فوري دون (*tasks)[slot] = None! الخانة تظل مشغولة للأبد!
    return Err("sched: entry point not in executable segment");
}

for seg in &info.segments[..info.segment_count] {
    if seg.vaddr < stack_end && seg_end > stack_base {
        // ⚠️ خروج فوري ثانٍ دون تفريغ الخانة!
        return Err("sched: ELF segment overlaps user stack");
    }
}
```

### سيناريو الكارثة (Disaster Scenario)
يقوم تطبيق بتشغيل برنامج مساعد تالف أو مهاجم يرسل حزمة ELF تم التلاعب بنقطة دخولها لتشير لمقطع للقراءة فقط. يستدعي النظام `sys_spawn` ويفشل الفحص. تتكرر العملية عند كل محاولة إعادة تشغيل للبرنامج التالف. بعد 64 محاولة، تصبح جميع خانات العمليات مشغولة بـ Sentinels يتيمة، ويتوقف خادم العمليات كلياً عن إنشاء أي مهام جديدة، مما يجبر النظام على إعادة التشغيل الإجباري.

### خطوات العلاج (Remediation Steps)
1. تأجيل حجز الخانة ووضع الـ Sentinel إلى ما بعد اجتياز جميع فحوصات سلامة مقاطع ونقاط دخول ELF.
2. وضع مسار تنظيف وتراجع صريح (Rollback Guard) يقوم بضبط `(*tasks)[slot] = None` تحت `SPAWN_LOCK` إذا فشل أي فحص تحليلي قبل الدخول في مرحلة تخصيص الذاكرة.

---

## الخلاصة وجدول التتبع التراكمي (Cumulative Vulnerability Matrix)

| المشكلة | المكون المتأثر | التصنيف | الخطورة المعمارية |
|---|---|---|---|
| **#190** | `core/src/syscall/ipc.rs` | Client Stale Stamp Poisoning & Permanent Multi-Server RPC Deadlock | **Critical (8.2)** |
| **#191** | `core/src/syscall/signal.rs` | Premature `Blocked` State Before CPU Yield Causing Split-Brain SMP Execution | **Critical (9.0)** |
| **#192** | `core/src/sched/mod.rs` | Premature `Ready` Transition Outside `SCHED_LOCK` Causing Multi-Core Stack Smash | **Critical (9.0)** |
| **#193** | `core/src/sched/spawn.rs` & `mod.rs` | $O(N^2)$ Kernel Stack Cross-Mapping Without TLB Invalidation & Speculative Leak | **High (7.5)** |
| **#194** | `core/src/sched/spawn.rs` | Task Slot Sentinel Leak on ELF Entry/Overlap Failures Exhausting Max Tasks | **High (6.5)** |

> بلغ إجمالي المشاكل المعمارية والثغرات الموثقة حتى نهاية هذه الدفعة **194 مشكلة معمارية وتدقيقية متقدمة** في صميم نواة Qet4 / Tamra OS.
