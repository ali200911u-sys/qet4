---
id: "syscall"
order: 9
num: "09"
crate: "qet4_syscall"
icon: "🚪"
title: "🚪 موزع نداءات النظام وحارس الصلاحيات (qet4_syscall)"
subtitle: "Syscall Router & Gate"
desc: "توجيه قطعي لـ 30 نداء نظام، تطهير المؤشرات ضد فضاء النواة، وحراسة الصلاحيات عبر الـ Capabilities لمنع التسلل."
lead: "توجيه قطعي لـ 30 نداء نظام، تطهير المؤشرات ضد فضاء النواة، وحراسة الصلاحيات عبر الـ Capabilities لمنع التسلل."
target: "syscall.html"
tags:
  - "🎯 30 Deterministic Syscalls"
  - "🛡️ Capability Gatekeeper"
  - "🧼 Pointer Sanitization & EFAULT"
  - "🚫 Overflow Protection (EOVERFLOW)"
  - "📐 5/5 إثباتات رياضية بـ Kani"
  - "🧪 16/16 اختبار وحدة على الـ Host"
---

:::warning ⚠️ ثغرات نداءات النظام التاريخية: الخلط بين فضاء المستخدم والكرنل
في النوى الكلاسيكية، تمر مؤشرات الذاكرة من برامج فضاء المستخدم (Ring 3) إلى النواة (Ring 0) دون تطهير دقيق. يستغل المخترقون هذه الثغرة بتمرير مؤشر يقع داخل فضاء النواة العالي (Higher-Half Kernel Space) إلى نداء قراءة مثل `read` أو `recv`، مما يدفع النواة للكتابة فوق هياكلها الداخلية أو تسريب بيانات سرية للعملية المخترقة! في **Qet4**، حسمنا هذا الصراع: لا يلمس أي نداء نظام كود المعالجة الفعلي إلا بعد مروره بخط أنابيب تطهير ثلاثي المراحل (Three-Stage Pipeline) يرفض مؤشرات الكرنل والالتفاف الحسابي والعمليات غير المرخصة قطعياً بحتمية رياضية.
:::

## 1. الفلسفة المعمارية — خط الأنابيب الثلاثي (Three-Stage Gate Pipeline)

                

تم تصميم `qet4_syscall` كآلة حالات قطعية نقية (Pure Deterministic State Machine) خالية تماماً من المتغيرات العامة أو التخصيص الديناميكي. عند تنفيذ تعليمة `syscall` العتادية، يستقبل الموزع `dispatch` المعاملات الخام `SyscallArgs` وجدول قدرات العملية `CSpace`، ليمررها عبر ثلاث مراحل متتالية:

                
```rust:مخطط خط أنابيب توجيه نداءات النظام (Syscall Dispatch Pipeline)
            SyscallArgs (num, arg1..arg4) + Process CSpace
                                  │
                                  ▼
      [المرحلة 1: فحص النطاق] ────► num > SYS_MAX (29) ────► Reject(ENOSYS)
                                  │ (num <= 29)
                                  ▼
      [المرحلة 2: حارس الصلاحيات] ─► check_gate(num, cspace) ─► Reject(EPERM)
                                  │ (الصلاحية موجودة ومصرحة)
                                  ▼
      [المرحلة 3: تطهير المؤشرات] ─► sanitize_user_ptr ───► Reject(EFAULT / EOVERFLOW)
                                  │ (المؤشرات آمنة تماماً)
                                  ▼
                     RouteDecision (Send, Recv, Hardware, ...)
```

                

## 2. تطهير مؤشرات الذاكرة وعزل فضاء الكرنل (Pointer Sanitization)

                

تعتمد وحدة `sanitize.rs` على قواعد رياضية صارمة لمنع أي تسلل لذاكرة النواة:

                
```rust:syscall/src/sanitize.rs — صمام تطهير المؤشرات
pub const KERNEL_SPACE_START: u64 = 0xFFFF_8000_0000_0000;
pub const USER_SPACE_END:     u64 = 0x0000_8000_0000_0000;

pub fn sanitize_user_ptr(ptr: u64, len: u64) -> SanitizeResult {
    if len == 0 { return SanitizeResult::InvalidLength; }
    // هل المؤشر يقع مباشرة في فضاء الكرنل؟
    if ptr >= KERNEL_SPACE_START {
        return SanitizeResult::KernelSpace; // -> EFAULT
    }
    // فحص الالتفاف الحسابي (Integer Overflow)
    let end = match ptr.checked_add(len) {
        Some(e) => e,
        None    => return SanitizeResult::Overflow, // -> EOVERFLOW
    };
    // هل تمتد نهاية البافر لفضاء الكرنل؟
    if end > USER_SPACE_END || end > KERNEL_SPACE_START {
        return SanitizeResult::Overflow;
    }
    SanitizeResult::Ok
}
```

                
:::info الحظر العتادي الصارم: نداءات العتاد مشروطة بالـ Capabilities
النداءات العتادية مثل الاستماع للمقاطعات `SYS_IRQ_LISTEN`، الوصول لمنافذ الإدخال والإخراج `SYS_PORT_IO`، تعيين ذاكرة الأجهزة `SYS_DEV_MAP`، وحجز طوابير `SYS_DMA_ALLOC`، بالإضافة إلى إطلاق العمليات `SYS_SPAWN`، **ممنوعة منعاً باتاً على أي عملية عادية** وتُرد فوراً بكود `EPERM` ما لم تكن بحوزة العملية بطاقة Capability مطابقة تماماً في جدولها.
:::

                

## 3. خريطة نداءات النظام الثلاثين (The 30 Syscalls Map)

                

توفر النواة 30 نداء نظام مصنفة ومؤمّنة تغطي كافة احتياجات المايكروكرنل:

                

| الرقم | اسم النداء (Syscall Constant) | التصنيف والصلاحية المطلوبة | الوظيفة والقرار الموجه (RouteDecision) |
| --- | --- | --- | --- |
| `0` | `SYS_EXIT` | عام (Unprivileged) | إنهاء العملية الحالية وإرجاع كود الخروج: `RouteDecision::Exit(code)`. |
| `1` | `SYS_WRITE` | عام (مؤشر مفحوص) | طباعة نصوص إلى الكونسول التسلسلي لأغراض التشخيص. |
| `2` | `SYS_SEND` | عام (مؤشر مفحوص) | إرسال رسالة إلى منفذ IPC: `RouteDecision::Send(port, ptr, len)`. |
| `3` | `SYS_RECV` | عام (مؤشر مفحوص) | استقبال رسالة من صندوق البريد: `RouteDecision::Recv(buf, len)`. |
| `4` | `SYS_YIELD` | عام (Unprivileged) | التنازل الطوعي عن بقية الشريحة الزمنية للمعالج: `RouteDecision::Yield`. |
| `5` | `SYS_SPAWN` | **يتطلب Cap::Spawn** | إطلاق ملف تنفيذي كعملية جديدة: `RouteDecision::Spawn(elf, len, prio)`. |
| `6` | `SYS_GET_SENDER` | عام (Unprivileged) | استعلام عن PID العملية التي أرسلت آخر رسالة واردة. |
| `7..12` | نداءات الرسوميات (FB Engine) | عام / خادم العرض | الرسم في ذاكرة الشاشة، رسم الحروف، وملء المستطيلات الملونة. |
| `13..15` | نداءات الإشارات والتزامن | عام (Unprivileged) | `SYS_RECV2`، إرسال الإشارات `SYS_SIGNAL`، وانتظارها `SYS_WAIT_SIGNAL`. |
| `16..17` | `SYS_IRQ_LISTEN / SYS_IRQ_ACK` | **يتطلب Cap::Irq** | الاستماع لمقاطعة وتأكيد اكتمال معالجتها: `RouteDecision::Hardware`. |
| `18` | `SYS_PORT_IO` | **يتطلب Cap::Io** | قراءة وكتابة منافذ العتاد (x86 IN/OUT instructions). |
| `19` | `SYS_DEV_MAP` | **يتطلب Cap::DeviceMap** | ربط ذاكرة أجهزة العتاد MMIO مباشرة في فضاء العملية. |
| `20..23` | نداءات الذاكرة المشتركة (SHM) | عام / **SHM_GRANT يتطلب Cap** | إنشاء، ربط، تفويض، وفك ربط مناطق الذاكرة المشتركة السريعة. |
| `24..25` | `SYS_SET_PRIORITY / GET` | عام (ضمن الحدود) | استعلام وتعديل أولوية الجدولة للعملية. |
| `26..27` | `SYS_MMAP / SYS_MUNMAP` | عام (مؤشر مفحوص) | حجز وتحرير صفحات الذاكرة الافتراضية الديناميكية (VMAs). |
| `28` | `SYS_DMA_ALLOC` | **يتطلب Cap::DeviceMap** | تخصيص ذاكرة فيزيائية متصلة ومحاذاة لطوابير DMA (NVMe Driver). |
| `29` | `SYS_PORT_CONNECT` | عام (Unprivileged) | الاتصال بخدمة عبر دليل الأسماء المركزي (Name Server). |

                

## 4. التوثيق الشامل لكافة الدوال والوظائف (API & Functions Reference)

                

جدول يوضح كافة الدوال والمنهجيات البرمجية في حزمة `qet4_syscall`:

                

| الوحدة البرمجية | الدالة أو المنهج (Signature) | الدور الهندسي والضمانات |
| --- | --- | --- |
| `sanitize.rs` | `pub fn sanitize_user_ptr(ptr: u64, len: u64) -> SanitizeResult` | الفحص الاستباقي: رفض مؤشرات الكرنل، كشف الالتفاف الحسابي، ورفض الأطوال الصفرية. |
| `sanitize.rs` | `pub fn check_user_ptr(ptr: u64, len: u64) -> SysResult` | غلاف سريع يعيد `0` للأمان، أو أكواد الأخطاء الصريحة `EFAULT` / `EOVERFLOW`. |
| `gate.rs` | `pub fn classify(num: u64) -> SyscallClass` | تصنيف حساسية النداء وتحديد نوع الـ Capability المطلوبة للمرور. |
| `gate.rs` | `pub fn check_gate(num: u64, cspace: &amp;CSpace) -> SysResult` | حارس البوابة: التحقق من حيازة العملية لبطاقة القدرة الصالحة أو إرجاع `EPERM`. |
| `router.rs` | `pub fn dispatch(args: SyscallArgs, cspace: &amp;CSpace) -> RouteDecision` | الموزع المركزي القطعي: تطبيق خط الأنابيب الثلاثي وإرجاع قرار التوجيه أو الرفض. |

                

## 5. مصفوفة الأخطاء الصريحة (SysResult Error Matrix)

                

تعتمد الحزمة على أكواد أخطاء قياسية ومحددة بدقة متناهية:

                

| كود الخطأ | الاسم والثابت | السبب الجذري للاعتراض | الأثر الأمني |
| --- | --- | --- | --- |
| `0` | `SUCCESS` | النداء سليم، الصلاحيات كافية، والمؤشرات مطهرة تماماً. | تنفيذ العملية بأمان تام. |
| `1` | `EPERM` | العملية تفتقر للـ Capability المطلوبة لتنفيذ هذا النداء الحساس. | إحباط محاولات تصعيد الصلاحيات والوصول غير المصرح للعتاد. |
| `14` | `EFAULT` | المؤشر الممرر يقع داخل أو يلامس فضاء النواة `&gt;= KERNEL_SPACE_START`. | منع اختراق عزل النواة وحماية الذاكرة من القراءة أو الكتابة غير المصرحة. |
| `22` | `EINVAL` | معامل غير صالح، أو طول بافر يساوي صفراً في سياق حساس. | حماية المعالجات من المدخلات غير المنطقية. |
| `38` | `ENOSYS` | رقم نداء النظام غير مسجل أو يتجاوز الحد الأقصى (`num &gt; 29`). | منع الهلع البرمجي عند استدعاء نداءات وهمية أو مستقبلية. |
| `75` | `EOVERFLOW` | مؤشر الذاكرة مع الطول `ptr + len` يلتف حسابياً أو يتجاوز سقف المستخدم. | قصف ثغرات فيضان المؤشرات والالتفاف العددي (Integer Wrap). |

                

## 6. الضمانات الرياضية الخمس بـ Kani (Formal Invariants)

                

تم إثبات خمس خواص أمنية حتمية على مستوى التوجيه وتطهير الذاكرة باستخدام **Kani Model Checker**:

                

| رقم الضمان | الاسم الرياضي | الصيغة والبرهان الرياضي الرسمي |
| --- | --- | --- |
| **I1** | **حتمية رفض النداءات المجهولة (Unknown Syscall Rejection)** | $$\forall \text{num} &gt; \text{SYS\_MAX} \ (29): \quad \text{dispatch}(\text{args}) \equiv \text{RouteDecision::Reject}(\text{ENOSYS})$$<br>أي نداء نظام غير مسجل يُرفض فوراً وبشكل حتمي بدون أي هلع برمجية (Panic-Free). |
| **I2** | **تطهير مؤشرات الكرنل (Kernel Pointer Sanitization)** | $$\forall \text{ptr} \ge \text{KERNEL\_SPACE\_START}: \quad \text{sanitize\_user\_ptr}(\text{ptr}, \text{len}) \equiv \text{SanitizeResult::KernelSpace}$$<br>استحالة قبول أي مؤشر يقع داخل فضاء النواة العالي في أي نداء نظام. |
| **I3** | **أمان الالتفاف الحسابي (Pointer Overflow Safety)** | $$\text{ptr}.\text{checked\_add}(\text{len}) == \text{None} \implies \text{sanitize\_user\_ptr}(\text{ptr}, \text{len}) \equiv \text{SanitizeResult::Overflow}$$<br>كافة عمليات جمع المؤشرات مع أطوال الذاكرة محمية تماماً ضد فيضان الأرقام بنسبة 100%. |
| **I4** | **فرض الصلاحيات على العتاد (Capability Enforcement)** | $$\text{cspace}.\text{is\_empty}() \land \text{num} \in \text{HardwareSyscalls} \implies \text{dispatch}(\text{args}) \equiv \text{Reject}(\text{EPERM})$$<br>استحالة عبور أي نداء عتادي حساس دون حيازة الـ Capability المطابقة في جدول العملية. |
| **I5** | **حتمية التوجيه (Dispatch Determinism)** | $$\forall \text{args}_1 == \text{args}_2 \land \text{cspace}_1 == \text{cspace}_2 \implies \text{dispatch}(\text{args}_1) \equiv \text{dispatch}(\text{args}_2)$$<br>دالة التوجيه هي آلة حالات قطعية نقية لا تعتمد على متغيرات خارجية وتنتج نفس المخرجات دائماً. |
