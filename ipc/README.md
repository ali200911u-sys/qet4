# 📬 `qet4_ipc` — نظام التراسل بين العمليات النقي (Pure IPC Ring Buffer)

> **المسار:** `ipc/`  
> **النوع:** مكتبة مجردة تماماً (`#![no_std]`)  
> **الترخيص:** LicenseRef-Custom (Qet4 Custom License)  
> **الاعتماديات الخارجية:** صفر (`[dependencies]` فارغة)  
> **المعمارية:** مخزن حلقي دائري (Circular Ring Buffer FIFO) خالٍ تماماً من التخصيص الديناميكي (Zero-Alloc)  

---

## 📌 نبذة عامة والوظيفة الهندسية (Overview & Architectural Role)

حزمة `qet4_ipc` هي **شريان التواصل العصبي بين العمليات** في نظام Qet4 Microkernel.

في معمارية المايكروكرنل، تعيش كافة الخدمات الحيوية (خادم الملفات، خادم الرسوميات، تعريفات العتاد) كعمليات معزولة في فضاء المستخدم (Ring 3). لذا صُمم هذا النظام ليوفر:
1. **صناديق بريد حلقية عالية الأداء (`Mailbox`):** سعة 16 رسالة لكل عملية بحجم ثابت 256 بايت للرسالة.
2. **صفر تخصيص ديناميكي (`Zero-Alloc`):** مصفوفات ثابتة ومحددة سلفاً في الذاكرة دون الحاجة لـ Heap، مما يلغي خطر نفاد الذاكرة تحت ضغط التراسل العالي.
3. **حظر الكتابة الصامتة (Zero Silent Overwrite):** عند امتلاء الصندوق، يُرفض الطلب فوراً بخطأ صريح `QueueFull` لحماية الرسائل القديمة من التلف أو الفقدان.
4. **منع انتحال الهوية (Anti-Spoofing):** حقل `sender_pid` يُختم حصرياً من قبل النواة أثناء التمرير ولا يمكن للعملية المرسلة تزويره نهائياً.

```mermaid
flowchart LR
    subgraph Sender["العملية المرسلة (Sender PID A)"]
        MSG["رسالة ببيانات حتى 256 بايت"]
    end

    subgraph PortRouting["توجيه المنافذ (Port Routing)"]
        PORT["PortTable\n(حل رقم المنفذ إلى Slot الهدف)"]
    end

    subgraph MailboxQueue["صندوق بريد المستقبل (Receiver Mailbox)"]
        direction TB
        RB["Ring Buffer FIFO (16 خانة)\ntail = (head + count) % 16"]
        FULL{"هل الصندوق ممتلئ؟"}
        REJECT["رفض فوري: Err(QueueFull)\n(حماية الرسائل السابقة)"]
        ACCEPT["كتابة الرسالة في tail\ncount++"]

        FULL -->|نعم| REJECT
        FULL -->|لا| ACCEPT
    end

    subgraph Receiver["العملية المستقبلة (Receiver PID B)"]
        POP["pop() -> أقدم رسالة (head)\nhead = (head + 1) % 16\ncount--"]
    end

    Sender --> PORT
    PORT --> FULL
    ACCEPT --> RB
    RB --> POP
    POP --> Receiver
```

---

## 🔄 الخوارزمية الحلقية (Circular Ring Buffer Algorithm)

يعتمد صندوق البريد على مصفوفة ثابتة بحجم `MAILBOX_QUEUE_SIZE = 16`:
* **موقع الرسالة الأقدم (Head):** مؤشر الرسالة التالية للسحب.
* **عدد الرسائل الحالي (Count):** عدد الرسائل غير المقروءة $[0, 16]$.
* **موقع الرسالة الجديدة (Tail):** يُحسب حسابياً بالمعادلة:
  $$\text{tail} = (\text{head} + \text{count}) \pmod{16}$$
* **عملية الدفع (`push`):**
  * إذا كان $\text{count} \ge 16$ ➔ يرجع خطأ `QueueFull` فوراً دون أي تعديل على المخزن.
  * إذا كان متاحاً ➔ تُخزن الرسالة في `queue[tail]` ويزيد $\text{count}$ بواحد.
* **عملية السحب (`pop`):**
  * تقرأ الرسالة من `queue[head]`.
  * ينتقل المؤشر: $\text{head} = (\text{head} + 1) \pmod{16}$.
  * ينقص العداد: $\text{count} = \text{count} - 1$.
* **المعاينة غير الهدامة (`peek`):**
  * تسمح للعملية بفحص ترويسة الرسالة الأقدم دون سحبها أو تغيير المؤشرات والعداد.

---

## 📦 تشريح الرسالة وتوجيه المنافذ

### 1. بنية الرسالة ([`IpcMessage`](file:///home/ameen/qtoom/qet4/ipc/src/message.rs#L16)):
```rust
pub struct IpcMessage {
    pub data:       [u8; 256], // حمولة البيانات (Payload) بحد أقصى 256 بايت
    pub len:        usize,     // الطول الفعلي للبيانات
    pub sender_pid: u64,       // هوية المرسل الحقيقية (مختومة من النواة)
}
```

### 2. جدول المنافذ ([`PortTable`](file:///home/ameen/qtoom/qet4/ipc/src/port.rs#L30)):
يمتلك كل برنامج جدول منافذ يحتوي على **16 منفذاً محلياً (`IpcPort`)**:
* يتيح للعملية ربط اسم منفذ مجرد (مثل منفذ 1 لخادم الرسوميات، منفذ 2 لنظام الملفات) بـ Slot الهدف.
* وظائف الجدول: `bind(port, slot)` للربط، `resolve(port)` للتحويل إلى المعرف الفعلي، و `unbind(port)` لإلغاء الربط.

---

## ⚙️ الواجهة البرمجية (Public API)

```rust
// إنشاء صندوق بريد فارغ
let mut mb = Mailbox::empty();

// بناء رسالة جديدة بحد أقصى 256 بايت وهوية مرسل
let msg = IpcMessage::new(b"GetStatus", sender_pid)?;

// إرسال الرسالة إلى الصندوق (FIFO)
mb.push(msg)?;

// معاينة الرسالة الأقدم دون سحبها
if let Some(peeked) = mb.peek() {
    let payload = peeked.payload();
}

// سحب الرسالة من الصندوق
if let Some(received) = mb.pop() {
    let sender = received.sender_pid;
    let data = received.payload();
}

// تصفير الصندوق وتفريغه عند موت العملية
mb.clear();

// إدارة المنافذ
let mut ports = PortTable::empty();
ports.bind(1, display_server_slot)?;
let target = ports.resolve(1)?;
```

---

## 🔬 الضمانات الرياضية المثبتة بـ Kani (Formal Proofs 5/5 ✅)

| اسم الإثبات (`Harness`) | الضمان الرياضي الصارم |
| :--- | :--- |
| `proof_fifo_invariant` | **حتمية الترتيب FIFO:** يثبت رياضياً أن الرسالة $A$ المدفوعة أولاً قبل الرسالة $B$ ستُسحب دائماً وحتماً قبل $B$ دون أي اختلال في الترتيب. |
| `proof_count_bounded` | **صيانة سعة العداد:** يثبت أن عداد الرسائل محصور دائماً وقطعياً داخل النطاق $[0, 16]$ تحت أي توليفة عشوائية متداخلة من عمليات `push` و `pop`. |
| `proof_tail_in_bounds` | **سلامة موقع الذيل:** يثبت أن مؤشر الذيل المحسوب بالمعادلة الحلقية يقع دائماً وأبداً داخل حدود المصفوفة $[0, 15]$. |
| `proof_no_silent_overwrite` | **انعدام الكتابة الصامتة:** يثبت أن محاولة الدفع لصندوق ممتلئ تفشل وترفض صراحة دون تعديل أي بايت واحد من الرسائل السابقة المحفوظة. |
| `proof_clear_determinism` | **حتمية التطهير:** يثبت أنه بمجرد استدعاء `clear()`، فإن الاستدعاء اللاحق لـ `pop()` يُرجع `None` مضموناً بنسبة 100% ويصفر العداد. |

---

## 🧪 اختبارات الوحدة (Unit Tests 13/13 ✅)

1. `test_empty_mailbox`: فحص تهيئة الصندوق والتأكد من خلوه ومطابقة العدادات.
2. `test_push_pop_single`: دفع رسالة واحدة واسترجاعها والتحقق من صحة الحمولة وهوية المرسل.
3. `test_fifo_order`: دفع 4 رسائل مرقمة والتأكد من استرجاعها بنفس التسلسل الدقيق.
4. `test_queue_full_no_overwrite`: ملء الصندوق بـ 16 رسالة ورفض الرسالة الـ 17 مع حماية أول رسالة.
5. `test_circular_wrap_around`: إجراء 30 دورة دفع وسحب مستمرة للتأكد من سلاسة الدوران الحلقي.
6. `test_pop_empty_returns_none`: محاولة السحب من صندوق فارغ والتأكد من العودة بـ None دون هلع.
7. `test_peek_non_destructive`: التحقق من أن معاينة الرسالة لا تنقص العداد ولا تغير المؤشرات.
8. `test_clear_and_reuse`: تطهير الصندوق بالكامل وإعادة استخدامه بنجاح.
9. `test_message_too_long_rejected`: رفض إنشاء أي رسالة تتجاوز حمولتها 256 بايت.
10. `test_max_and_empty_messages`: اختبار الحالات الحدية (رسالة 0 بايت ورسالة 256 بايت كاملة).
11. `test_mailbox_isolation`: التأكد من استقلالية صندوقي بريد لعمليتين مختلفتين وعدم تداخل الرسائل.
12. `test_port_bind_and_resolve`: ربط منفذ محلي بـ Slot الهدف وحله ثم فك الربط.
13. `test_count_accuracy`: التحقق من دقة العداد بعد عمليات دفع وسحب متداخلة غير متماثلة.

---

## 🚀 كيفية الاختبار والتحقق

```bash
# تشغيل اختبارات الوحدة الـ 13 على الـ Host:
bash ipc/test.sh

# تشغيل الإثباتات الرياضية الـ 5 بـ Kani:
bash ipc/kani.sh

# حزم المكتبة مع ملفات تكامل الكرنل (kernel/ipc/mod.rs & kernel/syscall/ipc.rs):
bash ipc/pack.sh
```
