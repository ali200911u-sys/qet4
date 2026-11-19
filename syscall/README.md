# 🚪 `qet4_syscall` — موزع نداءات النظام وحارس الصلاحيات النقي (Syscall Router & Capability Gatekeeper)

> **المسار:** `syscall/`  
> **النوع:** مكتبة مجردة تماماً (`#![no_std]`)  
> **الترخيص:** LicenseRef-Custom (Qet4 Custom License)  
> **الاعتماديات الخارجية:** تعتمد حصرياً على `qet4_cap` و `qet4_ipc`  
> **المعمارية:** خط دفاع ثلاثي المراحل (تطهير العناوين ➔ حراسة الصلاحيات ➔ التوجيه القطعي لـ 30 نداء نظام)  

---

## 📌 نبذة عامة والوظيفة الهندسية (Overview & Architectural Role)

حزمة `qet4_syscall` هي **خط الدفاع الأول وبوابة العبور الحصرية** بين فضاء المستخدم (Ring 3) وفضاء النواة (Ring 0).

عندما تُنفّذ أي عملية تعليمة `syscall`، يلتقط معالج التجميع [`syscall_entry.asm`](file:///home/ameen/qtoom/qet4/boot/x86_64/syscall_entry.asm) المعاملات ويحولها إلى هذه الحزمة النقية لتقوم بـ:
1. **التحقق من شرعية النداء:** رفض الأرقام المجهولة فوراً بكود `ENOSYS`.
2. **حراسة القدرات (Capability Gatekeeping):** منع أي عملية من التخاطب مع العتاد (المقاطعات، منافذ I/O، طوابير DMA، أو الذاكرة المشتركة) ما لم تبرز تصريحاً صريحاً (`Capability`) من جدولها `CSpace`.
3. **تطهير مؤشرات الذاكرة (Pointer Sanitization):** منع هجمات حقن المؤشرات والتأكد من عدم وصول أي مؤشر إلى فضاء النواة العالي (`EFAULT`) أو التسبب في التفاف حسابي (`EOVERFLOW`).
4. **التوجيه الحتمي (Deterministic Routing):** تحويل المعاملات الخام إلى قرار تشغيلي صريح ومطابق (`RouteDecision`) لتنفذه النواة.

```mermaid
flowchart TD
    subgraph SyscallIn["نداء النظام القادم من فضاء المستخدم (Ring 3)"]
        SYS["syscall (RAX=num, RDI=a1, RSI=a2, RDX=a3, R10=a4)"]
    end

    subgraph Pipeline["خط الدفاع ثلاثي المراحل (3-Stage Security Pipeline)"]
        direction TB
        S1{"المرحلة 1: فحص الرقم\nهل num <= SYS_MAX (29)؟"}
        S1_NO["رفض فوري: Err(ENOSYS)"]
        
        S2{"المرحلة 2: حارس الصلاحيات\nهل تملك العملية Capability كافية؟"}
        S2_NO["رفض فوري: Err(EPERM)"]

        S3{"المرحلة 3: تطهير المؤشرات\nهل المؤشرات داخل فضاء المستخدم وبلا التفاف؟"}
        S3_NO["رفض فوري: Err(EFAULT / EOVERFLOW)"]

        S1 -->|نعم| S2
        S1 -->|لا| S1_NO
        S2 -->|نعم| S3
        S2 -->|لا| S2_NO
    end

    subgraph RouteDecisionOut["قرار التوجيه النهائي (RouteDecision)"]
        RD["RouteDecision::Send / Recv / Hardware / Shm / Yield / Exit"]
    end

    SYS --> S1
    S3 -->|سليم| RD
    S3 -->|تالف| S3_NO
```

---

## 📜 جدول نداءات النظام الثلاثين (`numbers.rs`)

تحتوي الحزمة على المصدر الموحد للحقيقة لجميع نداءات النظام في Qet4 Microkernel:

| الرقم (`num`) | النداء (`Syscall`) | الصلاحية المطلوبة (`Capability`) | الوظيفة الهندسية |
| :---: | :--- | :--- | :--- |
| `0` | `SYS_EXIT` | غير مقيد (Unprivileged) | إنهاء تنفيذ العملية الحالية وإرجاع كود الخروج. |
| `1` | `SYS_WRITE` | غير مقيد (مع تطهير المؤشر) | طباعة نص على الطرفية الافتراضية. |
| `2` | `SYS_SEND` | غير مقيد (مع تطهير البافر) | إرسال رسالة IPC لصندوق بريد خدمة محددة. |
| `3` | `SYS_RECV` | غير مقيد (مع تطهير البافر) | استقبال رسالة IPC من صندوق البريد. |
| `4` | `SYS_YIELD` | غير مقيد | التنازل الطوعي عن بقية شريحة وقت المعالج. |
| `5` | `SYS_SPAWN` | **`CapType::Spawn` (Write)** | إطلاق عملية جديدة من ملف تنفيذي في الذاكرة. |
| `6` | `SYS_GET_SENDER`| غير مقيد | استعلام عن معرف العملية المرسلة للرسالة الأخيرة. |
| `7` | `SYS_DRAW` | غير مقيد | رسم بكسل أو نمط رسومي بسيط. |
| `8` | `SYS_READ_KEY` | غير مقيد | قراءة حرف من مخزن لوحة المفاتيح. |
| `9` | `SYS_GET_FB_INFO`| غير مقيد | قراءة أبعاد وعنوان شاشة الـ Framebuffer. |
| `10-12` | `SYS_DRAW_FB...` | غير مقيد (مع تطهير المؤشر) | عمليات الرسم المباشر وكتابة الحروف على الشاشة. |
| `13` | `SYS_RECV2` | غير مقيد (مع تطهير البافر) | استقبال رسالة IPC موسعة مع هوية المرسل. |
| `14-15`| `SYS_SIGNAL...` | غير مقيد | إرسال وانتظار الإشارات غير المتزامنة. |
| `16` | **`SYS_IRQ_LISTEN`**| **`CapType::Irq` (Read)** | الاستماع لمقاطعة عتادية محددة (مثل IRQ 1 للوحة المفاتيح). |
| `17` | **`SYS_IRQ_ACK`** | **`CapType::Irq` (Read)** | تأكيد استلام المقاطعة وإعادة تمكين خط العتاد. |
| `18` | **`SYS_PORT_IO`** | **`CapType::Io` (Write)** | القراءة والكتابة المباشرة على منافذ المعالج (I/O Ports). |
| `19` | **`SYS_DEV_MAP`** | **`CapType::DeviceMap` (Write)** | تعيين ذاكرة العتاد (MMIO) في فضاء عناوين العملية. |
| `20-21`| `SYS_SHM_CREATE/MAP`| غير مقيد | إنشاء وتعيين مساحة ذاكرة مشتركة (SHM). |
| `22` | **`SYS_SHM_GRANT`** | **`CapType::ShmHandle` (Grant)** | نقل ملكية أو منح حق الوصول لذاكرة مشتركة لعملية أخرى. |
| `23` | `SYS_SHM_UNMAP` | غير مقيد | فك ربط مساحة الذاكرة المشتركة. |
| `24-25`| `SYS_SET/GET_PRIO`| غير مقيد (تحت رقابة المجدول) | قراءة وضبط أولوية العملية في الجدولة. |
| `26-27`| `SYS_MMAP/MUNMAP`| غير مقيد | حجز وإلغاء مساحات الذاكرة الافتراضية. |
| `28` | **`SYS_DMA_ALLOC`**| **`CapType::DeviceMap` (Write)** | حجز ذاكرة فيزيائية متصلة لطوابير DMA (مثل NVMe Queues). |
| `29` | `SYS_PORT_CONNECT`| غير مقيد | الاتصال بمنفذ خدمة عبر خادم الأسماء (Name Server). |

---

## 🛡️ آليات الدفاع والتطهير الحسابي

### 1. تطهير المؤشرات وحماية فضاء النواة ([`sanitize.rs`](file:///home/ameen/qtoom/qet4/syscall/src/sanitize.rs)):
* **عزل فضاء النواة العالي (`Higher-Half Isolation`):**  
  يُمنع منعاً باتاً قبول أي مؤشر يقع في نطاق النواة:
  $$\text{ptr} \ge 0xFFFF\_8000\_0000\_0000 \implies \text{رفض فوري بـ } \mathbf{EFAULT}$$
* **مكافحة الالتفاف الحسابي (Overflow Immunity):**  
  استخدام `ptr.checked_add(len)` للتحقق من أن نطاق البافر يقع بالكامل داخل فضاء المستخدم الكانوني ($ptr + len \le 0x0000\_8000\_0000\_0000$) دون أي فيضان التفافي، وإلا يُرفض بـ $\mathbf{EOVERFLOW}$.
* **رفض الأطوال الصفرية:** منع تمرير $len = 0$ في النداءات الحساسة لتفادي أخطاء القسمة أو مؤشرات الحافة.

### 2. مصفوفة الأخطاء الصريحة ([`error.rs`](file:///home/ameen/qtoom/qet4/syscall/src/error.rs)):
تعتمد الحزمة قيماً صريحة في نطاق $u64$ العالي متوافقة مع اتفاقية معالجات x86_64:
* `ESUCCESS = 0` (نجاح).
* `ENOSYS    = u64::MAX` (نداء غير معروف).
* `EPERM     = u64::MAX - 1` (صلاحية Capability مفقودة).
* `EINVAL    = u64::MAX - 2` (معامل غير صالح أو حجم 0).
* `EOVERFLOW = u64::MAX - 3` (التفاف حسابي في المؤشر).
* `ENOMEM    = u64::MAX - 4` (امتلاء الذاكرة أو الطابور).
* `EFAULT    = u64::MAX - 5` (مؤشر يتداخل مع فضاء الكرنل).

---

## ⚙️ الواجهة البرمجية (Public API)

```rust
use qet4_syscall::{dispatch, SyscallArgs, RouteDecision, ENOSYS, EPERM};
use qet4_cap::CSpace;

// تجميع معاملات النداء الواردة من Assembly
let args = SyscallArgs {
    num:  rax,
    arg1: rdi,
    arg2: rsi,
    arg3: rdx,
    arg4: r10,
};

// التوجيه الحتمي عبر الموزع النقي
let decision = dispatch(args, &current_task.cspace);

match decision {
    RouteDecision::Send(port, ptr, len) => {
        // تنفيذ نداء التراسل
    }
    RouteDecision::Hardware(num, a1, a2) => {
        // تمرير آمن للعتاد بعد التحقق من الـ Capability
    }
    RouteDecision::Reject(err_code) => {
        // إرجاع كود الخطأ مباشرة في سجل RAX
    }
    RouteDecision::Yield => {
        // استدعاء تبديل السياق في المجدول
    }
    RouteDecision::Exit(code) => {
        // إنهاء العملية
    }
    _ => {}
}
```

---

## 🔬 الضمانات الرياضية المثبتة بـ Kani (Formal Proofs 5/5 ✅)

| اسم الإثبات (`Harness`) | الضمان الرياضي الصارم |
| :--- | :--- |
| `proof_unknown_syscall_rejection` | **حتمية رفض النداءات غير المسجلة:** يثبت رياضياً أن أي نداء برقم يتجاوز الحد الأقصى ($num > 29$) يُرفض حتماً بكود `ENOSYS` دون هلع. |
| `proof_kernel_pointer_sanitization` | **استحالة المساس بفضاء الكرنل:** يثبت أن أي مؤشر يقع في فضاء النواة العالي يُرفض قطعياً وبلا استثناء بكود `EFAULT`. |
| `proof_pointer_overflow_safety` | **أمان المؤشرات من الالتفاف:** يثبت أن أي محاولة تلاعب بقيم $ptr + len$ لإحداث التفاف حسابي (Integer Overflow) تُكتشف وتُطرد فوراً. |
| `proof_capability_enforcement` | **فرض حراسة الصلاحيات:** يثبت رياضياً استحالة عبور أي نداء عتادي حساس (IRQ, Port I/O, DMA, DevMap) ما لم تحز العملية Capability صريحة بحقوق كافية. |
| `proof_dispatch_determinism` | **حتمية آلة التوجيه:** يثبت أن دالة `dispatch` قطعية ونقية تماماً؛ نفس المدخلات والمعاملات تنتج نفس القرار دائماً ($A_1 = A_2 \implies D_1 = D_2$). |

---

## 🧪 اختبارات الوحدة (Unit Tests 16/16 ✅)

1. `test_unknown_syscall_rejected`: رفض الأرقام الوهمية المرتفعة (مثل 999).
2. `test_unknown_syscall_just_above_max`: رفض الرقم التالي للحد الأقصى مباشرة (`SYS_MAX + 1`).
3. `test_kernel_pointer_rejected`: كشف وطرد المؤشرات الواقعة في فضاء النواة العالي.
4. `test_kernel_pointer_in_send_rejected`: حماية نداء `SYS_SEND` من تمرير بافرات تقع في الكرنل.
5. `test_pointer_overflow_rejected`: رفض المؤشرات المسببة للالتفاف الحسابي عند حدود فضاء المستخدم.
6. `test_max_minus_one_overflow_rejected`: اختبار الحالات الحدية الصعبة للالتفاف الحسابي.
7. `test_irq_listen_without_cap_rejected`: حظر الاستماع للمقاطعات لعملية لا تملك `CapType::Irq`.
8. `test_port_io_without_cap_rejected`: حظر الوصول لمنافذ I/O لعملية لا تملك `CapType::Io`.
9. `test_dma_alloc_without_cap_rejected`: حظر حجز طوابير الـ DMA بدون `CapType::DeviceMap`.
10. `test_irq_listen_with_cap_allowed`: السماح بمرور الاستماع للمقاطعة لعملية تحمل الصلاحية المطابقة.
11. `test_port_io_with_cap_allowed`: السماح بمرور نداءات منافذ I/O للمشغلات المصرح لها.
12. `test_send_routes_correctly`: استخراج معاملات نداء `SYS_SEND` والتحقق من التوجيه السليم.
13. `test_recv_routes_correctly`: توجيه نداء `SYS_RECV` مع بافر الاستقبال المطهّر.
14. `test_spawn_without_cap_rejected`: حظر إطلاق عمليات جديدة على التطبيقات العادية بدون تفويض.
15. `test_yield_allowed_without_cap`: السماح بنداء `SYS_YIELD` لكافة العمليات بدون قيود أمنية.
16. `test_exit_routes_correctly`: توجيه نداء `SYS_EXIT` مع كود الخروج المحدد.

---

## 🚀 كيفية الاختبار والتحقق

```bash
# تشغيل اختبارات الوحدة الـ 16 على الـ Host:
bash syscall/test.sh

# تشغيل الإثباتات الرياضية الـ 5 بـ Kani:
bash syscall/kani.sh

# حزم المكتبة مع ملفات تكامل الكرنل (kernel/syscall/ & kernel/ipc/syscall_numbers.rs):
bash syscall/pack.sh
```
