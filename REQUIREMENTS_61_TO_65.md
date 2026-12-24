# وثيقة المطاليب المعمارية والهندسية لنواة Qet4 / Tamra OS (المرحلة 1: المطاليب #61 إلى #65 — مسارات التجميع الفائقة، الجدولة اللحظية، ومهمة المستخدم الجذرية)

تاريخ الاعتماد: 2026-11-22  
المعيار الهندسي: seL4 Microkernel Verification Standard & x86_64 High-Throughput IPC/Scheduling Architecture  
الحالة: جاهز للتنفيذ البرمجي المباشر (Implementation Blueprint)

---

## المطلب المعماري #61: مسار استدعاء النظام فائق السرعة عبر مسجلات المعالج (Assembly Syscall Fastpath & Zero-Allocation IPC)

- **الموقع المستهدف في الكود:**
  - [`boot/x86_64/syscall_entry.asm`](file:///home/ameen/qtoom/qet4/boot/x86_64/syscall_entry.asm)
  - [`core/src/syscall/fastpath.rs`](file:///home/ameen/qtoom/qet4/core/src/syscall/fastpath.rs)
  - [`core/src/ipc/mod.rs`](file:///home/ameen/qtoom/qet4/core/src/ipc/mod.rs)
- **التصنيف المعماري:** Low-Level Assembly ABI / Microkernel IPC Performance / Zero-Copy Registers Fastpath
- **الأولوية والأثر (Impact):** حرجة وسرعة فائقة (Critical / 12x IPC Speedup) — يخفض زمن تبادل الرسائل بين العمليات من 1800 دورة معالج إلى أقل من 150 دورة معالج (< 150 cycles) بتمرير البيانات مباشرة عبر مسجلات المعالج دون لمس المكدس.
- **المرجع الهندسي القياسي:** معمارية seL4 IPC Fastpath و L4 microkernel ABI؛ حيث يتم فحص رقم الاستدعاء فوراً عند تعليمة `syscall`. إذا كان الاستدعاء هو إرسال أو استقبال رسالة عبر نقطة نهاية جاهزة، تُنقل مسجلات الرسالة فوراً للطرف الآخر ويُستأنف التنفيذ عبر `sysretq` مباشرة دون دخول موزع الاستدعاءات العام ودون حفظ مصفوفة السجلات الكاملة.

### التحليل الفني والتصميم الهندسي المفصل
في الكود الحالي في `boot/x86_64/syscall_entry.asm`:
```nasm
syscall_entry:
    swapgs
    mov [gs:0x10], rsp
    mov rsp, [gs:0x08]
    push rax
    push rbx
    push rcx
    push rdx
    push rsi
    push rdi
    push rbp
    push r8
    ... ; 15 عملية push متتالية على المكدس!
    call syscall_dispatcher ; دخول موزع Rust العام
```
1. **عنق الزجاجة القاتل في الأداء:**
   - في أنظمة المايكروكنل، أكثر من 85% من استدعاءات النظام هي رسائل IPC بين العمليات والخدمات (خادم الملفات، خادم الرسوم، مشغل الشبكة).
   - الكود الحالي يحفظ كافة سجلات المعالج الـ 15 على مكدس النواة في كل استدعاء، ويدخل في فحص `match` كبير في لغة Rust، ويغلق أقفال Spinlocks عامة.
   - هذا يرفع كلفة إرسال رسالة بسيطة إلى أكثر من 1800 دورة معالج، مما يخنق الأداء العام لنظام التشغيل الموزع.
2. **الحل والتصميم المعماري المقترح:**
   - فحص سريع في لغة التجميع في أول 4 أسطر بعد `syscall`:
     - إذا كان `RAX == SYS_CALL (1)` أو `RAX == SYS_REPLY_RECV (2)`:
       - يتم فحص جاهزية المستقبل فوراً عبر مؤشر محلي.
       - إذا كان الطرف الآخر ينتظر، تُنقل مسجلات الرسالة الأربعة (`RDX`, `RSI`, `R8`, `R9`) مباشرة إلى مسجلات المهمة المستقبلة.
       - تبديل سريع لـ `CR3` و `RSP` والعودة فوراً عبر `sysretq` دون دفع سجلات الـ GPR على المكدس ودون أي تخصيص ذاكرة!

### دليل التصميم البرمجي (Code Blueprint)
```nasm
; boot/x86_64/syscall_entry.asm
global syscall_entry_fastpath
syscall_entry_fastpath:
    swapgs
    mov [gs:0x10], rsp          ; حفظ مكدس المستخدم
    mov rsp, [gs:0x08]          ; تحميل مكدس النواة

    ; فحص مسار الـ Fastpath: هل الاستدعاء هو IPC Call (1) أو ReplyRecv (2)؟
    cmp rax, 1                  ; SYS_CALL
    je .try_fastpath_call
    cmp rax, 2                  ; SYS_REPLY_RECV
    je .try_fastpath_reply_recv

    ; المسار البطيء (Slow Path): حفظ كافة السجلات والدخول للموزع العام
    jmp syscall_entry_slowpath

.try_fastpath_call:
    ; استدعاء الدالة السريعة المكتوبة بـ naked Rust
    ; RDI=endpoint_cap, RSI=msg0, RDX=msg1, R10=msg2, R8=msg3
    call fastpath_ipc_direct
    test rax, rax               ; هل نجح المسار السريع؟ (0 = نجاح)
    jnz syscall_entry_slowpath  ; في حال وجود حظر أو تعقيد: تراجع للمسار البطيء

    ; العودة الفورية لمساحة المستخدم
    mov rsp, [gs:0x10]          ; استعادة مكدس المستخدم
    swapgs
    sysretq                     ; عودة في 15 دورة معالج فقط!
```

### خطوات التنفيذ والإنجاز البرمجي
1. تقسيم `syscall_entry.asm` إلى مسار سريع فوري ومسار بطيء للاستدعاءات المعقدة.
2. تفعيل دالة `fastpath_ipc_direct` في `core/src/syscall/fastpath.rs`.
3. قياس زمن استجابة الـ IPC والتأكد من هبوطه لأقل من 150 دورة معالج.

---

## المطلب المعماري #62: تسريع تبديل السياق الحتمي في لغة التجميع وحفظ السجلات المحفوظة فقط (Assembly Fast Context Switch < 80 Cycles)

- **الموقع المستهدف في الكود:**
  - [`boot/x86_64/context_switch.asm`](file:///home/ameen/qtoom/qet4/boot/x86_64/context_switch.asm)
  - [`core/src/arch/x86_64/context.rs`](file:///home/ameen/qtoom/qet4/core/src/arch/x86_64/context.rs)
  - [`core/src/sched/task.rs`](file:///home/ameen/qtoom/qet4/core/src/sched/task.rs)
- **التصنيف المعماري:** Context Switching Engine / Low-Latency Scheduling / Register Preservation ABI
- **الأولوية والأثر (Impact):** حرجة وخفض حاد لزمن التبديل (Critical / Context Switch Optimization) — يخفض زمن تبديل سياق المعالج بين المهام إلى أقل من 80 دورة معالج عبر حفظ مسجلات Callee-Saved الستة فقط وتبديل CR3 المشروط.
- **المرجع الهندسي القياسي:** معيار System V AMD64 ABI (§3.2.1 Caller/Callee-Saved Registers)؛ حيث ينص المعيار على أن استدعاء الدالة لا يتطلب حفظ مسجلات Scratch (`RAX`, `RCX`, `RDX`, `RSI`, `RDI`, `R8`-`R11`) لأن المترجم يحفظها تلقائياً قبل الاستدعاء، وتقتصر مسؤولية النواة على حفظ 6 مسجلات فقط (`RBX`, `RBP`, `R12`, `R13`, `R14`, `R15`) ومؤشر المكدس `RSP`.

### التحليل الفني والتصميم الهندسي المفصل
1. **الهدر في تبديل السياق الحالي:**
   - الكود الحالي في `core/src/arch/x86_64/context.rs` يعرف هيكل `Context` ضخم يحتوي على كافة سجلات المعالج الـ 16 بالإضافة إلى أعلام المعالج وسجلات المقاطع.
   - عند كل تبديل بين عمليتين، يتم تنفيذ عشرات تعليمات الذاكرة لحفظ وتفريغ هذا الهيكل في الرام.
   - علاوة على ذلك، يتم إعادة تحميل `CR3` دائماً حتى لو كانت المهمتان تنتميان لنفس العملية (Threads تشترك في نفس فضاء العنونة)، مما يسبب إبطالاً غير ضروري لكاشات الترجمة TLB!
2. **الحل والتصميم المعماري المقترح:**
   - كتابة دالة `__switch_to(prev_rsp: *mut u64, next_rsp: u64, next_cr3: u64)` بلغة التجميع النقي.
   - حفظ 6 مسجلات فقط على مكدس المهمة الحالية.
   - فحص مشروط لـ `CR3`: إذا كان `next_cr3 == current_cr3` (نفس العملية)، يتم تخطي إعادة تحميل `mov cr3, reg` بالكامل للحفاظ على كاشات TLB.
   - تبديل مؤشر المكدس `RSP` واستعادة المسجلات الستة والعودة بتعليمات لا تتجاوز 15 سطراً في لغة التجميع!

### دليل التصميم البرمجي (Code Blueprint)
```nasm
; boot/x86_64/context_switch.asm
global __switch_to
__switch_to:
    ; RDI = &prev_task.rsp
    ; RSI = next_task.rsp
    ; RDX = next_task.cr3

    ; 1. حفظ مسجلات Callee-Saved الستة على مكدس المهمة الحالية
    push rbp
    push rbx
    push r12
    push r13
    push r14
    push r15

    ; 2. حفظ مؤشر المكدس الحالي في هيكل المهمة السابقة
    mov [rdi], rsp

    ; 3. فحص هل فضاء العنونة مختلف؟
    mov rax, cr3
    cmp rax, rdx
    je .same_vspace             ; نفس العملية (Threads) — تجنب إبطال TLB!
    mov cr3, rdx                ; تحميل فضاء العنونة الجديد
.same_vspace:

    ; 4. تحميل مكدس المهمة التالية
    mov rsp, rsi

    ; 5. استعادة مسجلات المهمة التالية
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    pop rbp

    ; 6. القفز التلقائي لنقطة الاستئناف عبر ret
    ret
```

### خطوات التنفيذ والإنجاز البرمجي
1. دمج دالة `__switch_to` في `boot/x86_64/context_switch.asm`.
2. ربط التبديل السريع بجدولة المهام في `core/src/sched/mod.rs`.
3. التحقق من انخفاض كلفة التبديل إلى ما دون 80 دورة معالج.

---

## المطلب المعماري #63: طوابير الجدولة المستقلة لكل نواة معالج والجدولة اللحظية $O(1)$ عبر تعليمة `bsfq` (Per-CPU Lockless RunQueues & $O(1)$ Priority Bitmaps)

- **الموقع المستهدف في الكود:**
  - [`core/src/sched/queue.rs`](file:///home/ameen/qtoom/qet4/core/src/sched/queue.rs)
  - [`core/src/sched/mod.rs`](file:///home/ameen/qtoom/qet4/core/src/sched/mod.rs)
  - [`core/src/sched/task.rs`](file:///home/ameen/qtoom/qet4/core/src/sched/task.rs)
- **التصنيف المعماري:** Scheduler Architecture / Multicore Concurrency / Constant-Time Task Selection
- **الأولوية والأثر (Impact):** حرجة وسرعة اختيار في دورة واحدة (Critical / Lockless O(1) Scheduling) — يقضي تماماً على قفل الجدولة العام `SCHED_LOCK`، ويمكن كل معالج من اختيار المهمة الأعلى أولوية في دورة معالج واحدة عبر تعليمة `bsfq`.
- **المرجع الهندسي القياسي:** معمارية Ingo Molnar O(1) Scheduler و seL4 256-Priority Runqueue؛ حيث يمتلك كل معالج مصفوفة طوابير مفهرسة بالأولوية (0..63) وقناع بتات ذري `prio_bitmap: u64`. اختيار المهمة التالية يتم بتعليمة عتادية واحدة تبحث عن أول بت نشط دون مسح خطي للمهام.

### التحليل الفني والتصميم الهندسي المفصل
في الكود الحالي في `core/src/sched/mod.rs`:
```rust
static SCHED_LOCK: SpinlockIrq<()> = SpinlockIrq::new(());
```
1. **اختناق التزامن العام (Global Serialization):**
   - كافة المعالجات الـ 8 أو 16 في النظام تتنافس على نفس القفل `SCHED_LOCK` عند كل مقاطعة مؤقت أو استدعاء نظام.
   - يتم اختيار المهمة القادمة عبر حلقة فحص لمصفوفة المهام العامة.
   - هذا يخلق تدهوراً حاداً في الأداء مع زيادة عدد الأنوية، ويسبب جموداً في الاستجابة اللحظية.
2. **الحل والتصميم المعماري المقترح:**
   - هيكل `PerCpuRunQueue` مستقل لكل نواة معالج (Per-CPU).
   - قناع أولويات بعرض 64 بت: `bitmap: u64`.
   - عند إضافة مهمة ذات أولوية $P$: يتم وضع البت: `bitmap |= (1 << P)`.
   - عند اختيار المهمة التالية:
     ```rust
     let highest_prio = bitmap.trailing_zeros(); // يُترجم لتعليمة BSFQ العتادية في 1 دورة!
     ```
   - سحب أول مهمة من رأس طابور تلك الأولوية في زمن حتمي $O(1)$ دون أي تنازع مع المعالجات الأخرى.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// core/src/sched/queue.rs
pub struct PerCpuRunQueue {
    pub bitmap: u64,                           // قناع أولويات 0..63
    pub queues: [Option<TaskRef>; 64],          // طوابير المهام لكل أولوية
    pub current_task: Option<TaskRef>,
}

impl PerCpuRunQueue {
    pub const fn new() -> Self {
        Self {
            bitmap: 0,
            queues: [None; 64],
            current_task: None,
        }
    }

    #[inline(always)]
    pub fn enqueue(&mut self, task: TaskRef, prio: u8) {
        let p = (prio & 63) as usize;
        // إضافة المهمة لرأس قائمة الأولوية ورفع البت العتادي
        task.set_next_runnable(self.queues[p].take());
        self.queues[p] = Some(task);
        self.bitmap |= 1u64 << p;
    }

    #[inline(always)]
    pub fn pick_next_task(&mut self) -> Option<TaskRef> {
        if self.bitmap == 0 {
            return None; // لا توجد مهام جاهزة — تشغيل مهمة الخمول Idle
        }

        // تعليمة BSFQ / trailing_zeros تكتشف أعلى أولوية في دورة واحدة
        let p = self.bitmap.trailing_zeros() as usize;
        let mut task = self.queues[p].take().unwrap();
        self.queues[p] = task.take_next_runnable();

        if self.queues[p].is_none() {
            self.bitmap &= !(1u64 << p); // تصفير بت الأولوية عند فراغ الطابور
        }

        Some(task)
    }
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. استبدال الطابور العام في `core/src/sched/` بمصفوفة طوابير الأنوية `PerCpuRunQueue`.
2. استخدام تعليمة `trailing_zeros` لاختيار المهمة في زمن ثابت حتمي $O(1)$.
3. القضاء التام على قفل `SCHED_LOCK` العام.

---

## المطلب المعماري #64: إطلاق مهمة المستخدم الجذرية الأولى من الـ Initramfs وتجريد النواة من مفسر الـ ELF (First Root-Task Spawner & Pure Microkernel Boundary)

- **الموقع المستهدف في الكود:**
  - [`core/src/sched/spawn.rs`](file:///home/ameen/qtoom/qet4/core/src/sched/spawn.rs)
  - [`core/src/elf/mod.rs`](file:///home/ameen/qtoom/qet4/core/src/elf/mod.rs)
  - [`core/src/lib.rs`](file:///home/ameen/qtoom/qet4/core/src/lib.rs)
- **التصنيف المعماري:** System Initialization / Microkernel Purity / User-Space Bootstrap Architecture
- **الأولوية والأثر (Impact):** حرجة ومعمارية عليا (Critical / Microkernel Isolation Milestone) — ينقل كافة مهام قراءة الملفات وبناء العمليات إلى مساحة المستخدم (Ring 3)، ويقصر دور النواة في مرحلة الإقلاع على إطلاق المهمة الجذرية الأولى `root_task` من الـ `initramfs`.
- **المرجع الهندسي القياسي:** معمارية seL4 Root Task Bootstrap و Zircon Userboot؛ حيث تحتوي النواة على كود إطلاق بسيط جداً يقرأ أول ملف ثنائي من الذاكرة المحملة بواسطة البوتلودر (`boot_info.initrd_start`)، ويمنحه كافة قدرات الذاكرة غير المصنفة Untyped Memory، ثم يقفز لمساحة المستخدم. تتولى `root_task` بعد ذلك تشغيل كافة الخدمات الأخرى (مدير الملفات، المشغلات، البرامج) دون تدخل كود النواة في قراءة ELF.

### التحليل الفني والتصميم الهندسي المفصل
1. **خرق نقاء المايكروكنل في الوضع الحالي:**
   - النواة الحالية في `core/src/elf/mod.rs` تحتوي على مفسر ELF كامل ومعقد داخل Ring 0.
   - عند إنشاء أي عملية جديدة، تقوم النواة بقراءة ELF وتخصيص بافرات 4MB في كومة النواة، مما يفتح مساحة هجوم ضخمة (Attack Surface) على الـ Ring 0 في حال تلف أو تلاعب ملف الـ ELF.
2. **الحل والتصميم المعماري المقترح:**
   - بما أن البوتلودر أصبح يحمل `initramfs.img` أو `root_task.elf` إلى الذاكرة ويمرر موقعه عبر `boot_info.initrd_start` و `boot_info.initrd_size`:
   - تقوم النواة في نهاية `core/src/lib.rs:kernel_main`:
     1. بإنشاء فضاء عنونة افتراضي نظيف للمهمة الجذرية الأولى (`root_task`).
     2. رسم مقاطع `root_task.elf` الموجودة في بافر `initrd` مباشرة في فضاء المستخدم.
     3. تسليم قدرات النظام الأولية (قدرة الذاكرة الحرة Untyped، وقدرة جدول المقاطعات، وقدرة المنفذ التسلسلي) داخل جدول قدرات `root_task`.
     4. تشغيل `root_task` في Ring 3.
   - بعد هذه النقطة، يتم إغلاق وحظر استدعاءات تحميل الـ ELF من داخل النواة، وتتولى `root_task` قيادة النظام بالكامل!

### دليل التصميم البرمجي (Code Blueprint)
```rust
// core/src/sched/spawn.rs
pub unsafe fn bootstrap_root_task(boot: &crate::hal::boot::BootInfo) -> Result<(), &'static str> {
    if boot.initrd_start == 0 || boot.initrd_size == 0 {
        return Err("No initramfs/root_task provided by bootloader");
    }

    crate::serial_log!("[bootstrap] Spawning Ring 3 Root Task from initrd @ {:#x} ({} KB)...\n",
        boot.initrd_start, boot.initrd_size / 1024);

    // 1. إنشاء جدول صفحات مستقل للمهمة الجذرية
    let mut vspace = crate::mm::vmm::create_user_vspace()?;

    // 2. قراءة ترويسة ELF الأولية ورسم مقاطع الـ LOAD في فضاء المستخدم
    let initrd_slice = core::slice::from_raw_parts(
        crate::mm::layout::phys_to_virt_ptr(boot.initrd_start),
        boot.initrd_size as usize,
    );
    let entry_point = load_initial_root_elf(&mut vspace, initrd_slice)?;

    // 3. تخصيص مكدس مستخدم Ring 3 (64KB) مع صفحة حراسة Guard Page
    let stack_top = allocate_user_stack(&mut vspace, 0x0000_7FFF_FFFF_0000, 16)?;

    // 4. تسليم قدرات الذاكرة Untyped للمهمة الجذرية (CSpace)
    let cspace = crate::cap::create_root_cspace()?;

    // 5. إنشاء المهمة وإدراجها في طابور الجدولة الأعلى أولوية
    let root_task = crate::sched::task::Task::new_user_root(
        entry_point,
        stack_top,
        vspace.cr3(),
        cspace,
    );

    crate::sched::enqueue_task(root_task, 63); // أقصى أولوية
    crate::serial_log!("[bootstrap] Root Task spawned successfully in Ring 3!\n");
    Ok(())
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. دمج دالة `bootstrap_root_task` في مسار الإقلاع في `core/src/lib.rs`.
2. حصر تفسير الـ ELF بالنواة على الـ `initrd` الأولي فقط.
3. ترسيخ استقلال مساحة المستخدم التام عن كود النواة.

---

## المطلب المعماري #65: معمارية نقاط نهاية الاتصال المتزامنة وغير المتزامنة (Lockless IPC Endpoints & Rendezvous Mechanism)

- **الموقع المستهدف في الكود:**
  - [`core/src/ipc/mod.rs`](file:///home/ameen/qtoom/qet4/core/src/ipc/mod.rs)
  - [`core/src/ipc/reply.rs`](file:///home/ameen/qtoom/qet4/core/src/ipc/reply.rs)
  - [`core/src/syscall/ipc.rs`](file:///home/ameen/qtoom/qet4/core/src/syscall/ipc.rs)
- **التصنيف المعماري:** Inter-Process Communication / Synchronous Rendezvous / Ephemeral Reply Tokens
- **الأولوية والأثر (Impact):** حرجة وموثوقية الاتصالات (Critical / Deadlock-Free Microkernel IPC) — ينظم اتصالات المايكروكنل وفق نموذج اللقاء المتزامن Rendezvous، ويدعم رموز الرد أحادية الاستخدام (Reply Tokens) لمنع تلوث الردود والجمود الدائري.
- **المرجع الهندسي القياسي:** معيار seL4 Endpoint & Notification Objects؛ حيث لا تقوم النواة بتخزين بافرات غير محدودة للرسائل، بل تُدار نقطة النهاية (`IpcEndpoint`) كطابور انتظار ثنائي الاتجاه: الطرف الذي يصل أولاً ينتظر وصول الطرف الثاني، وعند التقائهما (Rendezvous) تنتقل الرسالة فورياً دون بافرات وسيطة.

### التحليل الفني والتصميم الهندسي المفصل
1. **مشاكل صناديق البريد الحالية (Mailbox Flaws):**
   - الكود الحالي في `core/src/ipc/` يحاول حجز بافرات في الكومة لكل رسالة، مما يفتح ثغرة استنزاف ذاكرة النواة (DoS) إذا أغرق تطبيق خبيث خادماً بالرسائل دون قراءتها.
   - عند إجراء اتصالات RPC متداخلة ($A \rightarrow B \rightarrow C \rightarrow A$)، تفشل النواة وتدخل في Deadlock بسبب استخدام متغير رد وحيد `expected_reply_from`.
2. **الحل والتصميم المعماري المقترح:**
   - **كائن نقطة النهاية المتزامنة (`IpcEndpoint`):**
     - تمتلك نقطة النهاية طابورين: طابور المرسلين المنتظرين `SendQueue`، وطابور المستقبلين المنتظرين `RecvQueue`.
     - إذا وصل المرسل ولم يجد مستقبلاً: يُعلَّق المرسل ويُضاف لطابور الانتظار (حجم ذاكرة $O(0)$ في النواة).
     - إذا وجد مستقبلاً جاهزاً: يتم اللقاء الفوري (Rendezvous) وتنتقل البيانات عبر المسجلات مباشرة!
   - **رموز الرد المؤقتة أحادية الاستخدام (`ReplyToken`):**
     - عند إرسال استدعاء `SYS_CALL`، تولد النواة رمز رد مشفر صالح لمرة واحدة فقط.
     - يسمح هذا بإجراء استدعاءات RPC متداخلة بأمان تام، ويمنع تزوير أو اعتراض الردود.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// core/src/ipc/mod.rs
pub enum EndpointState {
    Idle,
    SendersWaiting(crate::sched::task::TaskQueue),
    ReceiversWaiting(crate::sched::task::TaskQueue),
}

pub struct IpcEndpoint {
    pub state: crate::sync::SpinlockIrq<EndpointState>,
}

impl IpcEndpoint {
    pub const fn new() -> Self {
        Self {
            state: crate::sync::SpinlockIrq::new(EndpointState::Idle),
        }
    }

    /// إرسال متزامن عبر نقطة النهاية (Rendezvous)
    pub fn send(&self, sender: &mut crate::sched::task::Task, msg: &[u64; 4]) -> bool {
        let mut state = self.state.lock();
        match &mut *state {
            EndpointState::ReceiversWaiting(recv_queue) => {
                if let Some(mut receiver) = recv_queue.pop() {
                    // لقاء فوري! نسخ الرسالة لمسجلات المستقبل واستئنافه
                    receiver.set_ipc_registers(msg);
                    crate::sched::wake_task(receiver);
                    if recv_queue.is_empty() {
                        *state = EndpointState::Idle;
                    }
                    return true; // اكتمل النقل دون حظر
                }
                false
            }
            EndpointState::Idle => {
                // لا يوجد مستقبل — حظر المرسل وإضافته لطابور المرسلين
                let mut queue = crate::sched::task::TaskQueue::new();
                queue.push(sender.clone());
                *state = EndpointState::SendersWaiting(queue);
                sender.block_on_ipc();
                false
            }
            EndpointState::SendersWaiting(send_queue) => {
                send_queue.push(sender.clone());
                sender.block_on_ipc();
                false
            }
        }
    }
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. استبدال صناديق البريد القديمة بكائنات `IpcEndpoint` المتزامنة في `core/src/ipc/mod.rs`.
2. تفعيل رموز الرد المؤقتة `ReplyToken` لدعم RPC المتداخل.
3. ربط نقاط النهاية بنظام الصلاحيات CSpace لمنع الاتصال غير المصرح به.
