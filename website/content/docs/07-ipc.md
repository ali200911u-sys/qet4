---
id: "ipc"
order: 7
num: "07"
crate: "qet4_ipc"
icon: "📬"
title: "📬 صناديق التراسل الحلقية (qet4_ipc)"
subtitle: "Inter-Process Communication"
desc: "صناديق بريد دائرية Ring Buffer سعة 16 رسالة بـ 256 بايت، انعدام التخصيص، ومنع الكتابة الصامتة والتزوير عبر المنافذ."
lead: "صناديق بريد دائرية Ring Buffer سعة 16 رسالة بـ 256 بايت، انعدام التخصيص، ومنع الكتابة الصامتة والتزوير عبر المنافذ."
target: "ipc.html"
tags:
  - "🔄 Circular Ring Buffer FIFO"
  - "🚫 Zero Dynamic Allocation"
  - "🛡️ Anti-Spoofing Sender PID"
  - "⛔ No Silent Overwrite"
  - "📐 5/5 إثباتات رياضية بـ Kani"
  - "🧪 13/13 اختبار وحدة على الـ Host"
---

:::warning ⚠️ كارثة الكتابة الصامتة وتزوير الهويات في الـ IPC الكلاسيكي
في كثير من النوى، تُصمم طوابير التراسل الدائرية بشكل ساذج بحيث تقوم بكتابة الرسائل الجديدة فوق أقدم الرسائل عند امتلاء الطابور (Overwrite on Full) دون إشعار المرسل بخطأ! هذا السلوك يؤدي لكوارث لا يمكن تعقبها: تختفي رسائل حيوية (مثل إشعارات الإغلاق أو أوامر نظام الملفات) بصمت، مما يُفقد العمليات اتساقها. أضف إلى ذلك ثغرة تزوير هوية المرسل (Sender Spoofing) عندما يُسمح للعملية بتمرير رقم الـ PID الخاص بها يدوياً! في **Qet4**، كسرنا هذه الثغرات: الطابور يرفض الكتابة الصامتة بحتمية رياضية، وهوية المرسل `sender_pid` يختمها الكرنل حصرياً من سجلات المعالج الموثوقة.
:::

## 1. الفلسفة المعمارية — طوابير حلقية خالية من الذاكرة الديناميكية (Zero-Alloc Mailbox)

                

تم بناء `qet4_ipc` حول مفهوم صندوق البريد الحلقي `Mailbox` المخصص لكل عملية، بسعة ثابتة تبلغ 16 رسالة بحجم أقصى 256 بايت للرسالة الواحدة:

                
```rust:مخطط الطابور الحلقي الدائري (Circular Ring Buffer Topography)
                    +---+---+---+---+---+---+---+---+
                    | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 |
                    +---+---+---+---+---+---+---+---+
                      ▲                   ▲
                      │                   │
                     HEAD                TAIL = (HEAD + COUNT) % 16
                (أقدم رسالة للسحب)     (موقع الرسالة الجديدة القادمة)
                      │                   │
                     POP                 PUSH
                      │                   │
                      ▼                   ▼
                 [قراءة الرسالة]     [فحص: هل الطابور ممتلئ؟]
               HEAD = (HEAD+1)%16    امتلاء = Err(QueueFull) فوراً!
```

                

## 2. تشريح الرسالة وحماية الهوية (Message Anatomy & Anti-Spoofing)

                

تتألف رسالة الـ IPC من بافر بايتات ثابت محصن ضد التلاعب، جنباً إلى جنب مع حقل هوية المرسل الحصري:

                
```rust:ipc/src/message.rs — بنية IpcMessage المحصنة
/// الحجم الأقصى لبيانات الرسالة الواحدة (256 بايت)
pub const MAX_MSG_LEN: usize = 256;

/// رسالة IPC واحدة — ثابتة الحجم، خالية من Heap Allocation
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IpcMessage {
    pub data:       [u8; MAX_MSG_LEN],
    pub len:        usize,
    pub sender_pid: u64, // ← يختمه الكرنل فقط، يستحيل تزويره من فضاء المستخدم!
}
```

                
:::info الحظر الأمني القطعي: حتمية رفض الكتابة الصامتة (Zero Silent Overwrite)
إذا وصل صندوق البريد إلى طاقته القصوى (16 رسالة)، فإن أي محاولة إرسال جديدة تفشل فوراً وتُرجع خطأ `IpcError::QueueFull` دون لمس أو تعديل أي بايت من الرسائل السابقة. هذا يمنح المرسل إشعاراً فورياً بأن القناة مزدحمة ليقوم إما بالانتظار (Block/Yield) أو إعادة المحاولة لاحقاً.
:::

                

## 3. جدول المنافذ وتوجيه القنوات (Port Table & Resolution)

                

توفر وحدة `PortTable` طبقة تجريد محلية تسمح لكل عملية بامتلاك 16 منفذاً محلياً (Ports) ترتبط بالخدمات الأخرى:

                <ul class="rich-ul">
                    <li>**المنفذ 1 (Port 1):** محجوز عالمياً لخدمة دليل الأسماء `name_server`.</li>
                    <li>**الربط القطعي (Deterministic Bind):** عبر `pt.bind(port_idx, target_slot)` يتم ربط المنفذ بالخانة الفعلية للخدمة في جدول العمليات.</li>
                    <li>**الحل السريع (O(1) Resolution):** عند استدعاء `pt.resolve(port_idx)`، يتم استخراج خانة الهدف في دورة معالج واحدة دون الحاجة للبحث الخطي أو تفريغ قنوات الذاكرة.</li>
                </ul>

                

## 4. التوثيق الشامل لكافة الدوال والوظائف (API & Functions Reference)

                

جدول يوضح كافة الدوال والمنهجيات البرمجية في حزمة `qet4_ipc`:

                

| الوحدة البرمجية | الدالة أو المنهج (Signature) | الدور الهندسي والضمانات |
| --- | --- | --- |
| `message.rs` | `pub const fn IpcMessage::empty() -> Self` | توليد رسالة مصفّرة بطول 0 وهوية مرسل 0 لتهيئة مصفوفات الصناديق. |
| `message.rs` | `pub fn IpcMessage::new(payload, sender_pid) -> Result&lt;Self, IpcError&gt;` | بناء رسالة مع فحص طول البافر؛ رفض أي حمولة تتجاوز 256 بايت بـ `MessageTooLong`. |
| `message.rs` | `pub fn IpcMessage::payload(&amp;self) -> &amp;[u8]` | استخراج شريحة البايتات الحقيقية حصراً `&amp;self.data[..self.len]` متجاهلة بقية المصفوفة. |
| `mailbox.rs` | `pub const fn Mailbox::empty() -> Self` | تهيئة صندوق بريد جديد بمؤشر رأس `head = 0` وعداد رسائل `count = 0`. |
| `mailbox.rs` | `pub fn Mailbox::is_empty(&amp;self) -> bool` | فحص فوري سريع: هل الصندوق خالٍ من الرسائل (`count == 0`). |
| `mailbox.rs` | `pub fn Mailbox::is_full(&amp;self) -> bool` | فحص فوري سريع: هل بلغ الصندوق طاقته القصوى (`count &gt;= 16`). |
| `mailbox.rs` | `pub fn Mailbox::count(&amp;self) -> usize` | استرجاع عدد الرسائل المنتظرة حالياً في الطابور الحلقي. |
| `mailbox.rs` | `pub fn Mailbox::free(&amp;self) -> usize` | حساب عدد الرسائل المتبقية التي يمكن للطابور استيعابها قبل الامتلاء (`16 - count`). |
| `mailbox.rs` | `pub fn Mailbox::push(&amp;mut self, msg: IpcMessage) -> Result&lt;(), IpcError&gt;` | إيداع الرسالة في موقع الذيل `(head + count) % 16` مع حظر الكتابة الصامتة عند الامتلاء. |
| `mailbox.rs` | `pub fn Mailbox::pop(&amp;mut self) -> Option&lt;IpcMessage&gt;` | سحب الرسالة الأقدم (FIFO)، تحريك مؤشر الرأس `head = (head + 1) % 16`، وخفض العداد. |
| `mailbox.rs` | `pub fn Mailbox::peek(&amp;self) -> Option&lt;&amp;IpcMessage&gt;` | معاينة الرسالة التالية دون إزالتها ودون تعديل مؤشرات الرأس أو العداد. |
| `mailbox.rs` | `pub fn Mailbox::clear(&amp;mut self)` | تطهير الصندوق بالكامل وتصفير الرسائل القديمة لمنع تسريب البيانات عند موت العملية. |
| `port.rs` | `pub const fn PortTable::empty() -> Self` | إنشاء جدول منافذ مصفّر يضم 16 منفذاً غير مفعّل لكل عملية مستحدثة. |
| `port.rs` | `pub fn PortTable::bind(&amp;mut self, port, target_slot) -> Result&lt;(), IpcError&gt;` | ربط معرف منفذ محلي بخانة العملية المستهدفة وتفعيل المنفذ (`active = true`). |
| `port.rs` | `pub fn PortTable::resolve(&amp;self, port) -> Result&lt;usize, IpcError&gt;` | حل المنفذ إلى خانة العملية المستهدفة في زمن $O(1)$ مع كشف المنافذ غير المربوطة. |
| `port.rs` | `pub fn PortTable::unbind(&amp;mut self, port) -> Result&lt;(), IpcError&gt;` | إلغاء ربط المنفذ وتعطيله لحماية القناة بعد إغلاق الخدمة أو إنهائها. |

                

## 5. مصفوفة الأخطاء الصريحة (IpcError Matrix)

                

تم حصر كافة حالات الفشل المحتملة في التراسل عبر مصفوفة قطعية:

                

| الخطأ (Variant) | السبب الجذري | الأثر في حال إهماله | إجراء الحماية في Qet4 |
| --- | --- | --- | --- |
| `QueueFull` | محاولة إرسال رسالة إلى صندوق يحتوي بالفعل على 16 رسالة. | سحق الرسائل القديمة بصمت وفقدان الاتساق البرمجي. | إرجاع الخطأ فوراً وحفظ كامل الرسائل القديمة الـ 16 دون مساس. |
| `QueueEmpty` | محاولة قراءة رسالة من صندوق بريد فارغ. | قراءة بيانات عشوائية أو هلع المترجم (Panic). | إرجاع `None` بأمان وتخيير العملية بين التعليق أو الاستمرار. |
| `MessageTooLong` | تمرير حمولة بيانات تتجاوز سقف 256 بايت. | فيض المخزن المؤقت Buffer Overflow وسحق المكدس. | فحص الحجم مسبقاً في أول سطر بـ `IpcMessage::new` ورفضه. |
| `PortNotBound` | محاولة إرسال رسالة عبر منفذ غير مهيأ أو تم فك ربطه. | إرسال رسائل في الفراغ أو للعملية الخاطئة. | التحقق الصارم من `port.active` ورفض الإرسال. |
| `PortOutOfRange` | استخدام رقم منفذ $\ge 16$. | تجاوز حدود مصفوفة المنافذ Out-of-Bounds. | فحص الحدود `port_idx &lt; MAX_PORTS` في كل استدعاء. |
| `InvalidTarget` | الخانة الهدف المسجلة في المنفذ لا تحتوي على عملية حية. | مراسلة عمليات ميتة أو خانات فارغة. | التدقيق الأمني عند التوجيه ورفض التسليم. |

                

## 6. الضمانات الرياضية الخمس بـ Kani (Formal Invariants)

                

تم إثبات خمس خواص رياضية مطلقة على مستوى الطابور الحلقي والمؤشرات باستخدام **Kani Model Checker**:

                

| رقم الضمان | الاسم الرياضي | الصيغة والبرهان الرياضي الرسمي |
| --- | --- | --- |
| **I1** | **حتمية ترتيب FIFO (FIFO Invariant)** | $$\text{push}(A) \prec \text{push}(B) \implies \text{pop}() \equiv A \land \text{pop}() \equiv B$$<br>الرسالة التي يتم إيداعها أولاً تُسحب دائماً أولاً، دون أي إمكانية لانعكاس أو تشويه الترتيب الزمني. |
| **I2** | **صيانة سعة العداد (Count Boundedness)** | $$\forall \text{ops} \in \{\text{push}, \text{pop}\}: \quad 0 \le \text{count} \le \text{MAILBOX\_QUEUE\_SIZE} \ (16)$$<br>استحالة التفاف عداد الرسائل أو خروجه عن النطاق المسموح تحت أي توليفة عشوائية من العمليات. |
| **I3** | **سلامة مؤشر الذيل (Tail In-Bounds)** | $$\forall \text{head} &lt; 16, \text{count} \le 16: \quad (\text{head} + \text{count}) \pmod{16} \in [0, 15]$$<br>موقع إيداع الرسالة الجديدة يقع حتماً داخل حدود المصفوفة الفعلية بدون أي تجاوز للذاكرة. |
| **I4** | **انعدام الكتابة الصامتة (No Silent Overwrite)** | $$\text{is\_full}() \land \text{push}(X) \implies \text{Err}(\text{QueueFull}) \land \text{count}_{\text{after}} \equiv \text{count}_{\text{before}}$$<br>محاولة دفع رسالة في صندوق ممتلئ تفشل قطعياً ولا تعدل أي بايت من الرسائل السابقة المخزنة. |
| **I5** | **حتمية التطهير (Clear Determinism)** | $$\text{clear}() \implies \text{pop}() \equiv \text{None} \land \text{is\_empty}() \equiv \text{true}$$<br>تطهير الصندوق يلغي فوراً كافة الرسائل ويعيد العداد إلى الصفر، مانعاً تسريب الرسائل بين العمليات. |
