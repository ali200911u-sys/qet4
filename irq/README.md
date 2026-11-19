# ⚡ صندوق المقاطعات النقي: `qet4_irq`
> **نظام تشغيل قطمير (Qet4 Microkernel) — الطبقة الرابعة: جدول إدارة وتوجيه مقاطعات العتاد**  
> `no_std` | خالي من التخصيص الديناميكي (`zero-alloc`) | خالي تماماً من المتغيرات العامة القابلة للتعديل (`zero static mut`) | مبرهن رياضياً بـ Kani (`Formal Verification`)

---

## 🧭 نظرة عامة (Overview)

في أنظمة المايكروكرنل الحديثة، يتم تشغيل برامج تعريف العتاد (Device Drivers) كعمليات مستخدم معزولة في فضاء المستخدم (`User Space`) التزاماً بمبدأ الامتيازات الأقل (Principle of Least Privilege). ومع ذلك، تتطلب مقاطعات العتاد (Hardware Interrupts) آلية بالغة الدقة لتوجيه الإشارات من المتحكم العتادي (Legacy 8259 Dual-PIC أو IO-APIC) إلى فضاء العملية المسؤولة، دون التسبب في عواصف مقاطعات (Interrupt Storms) ودون السماح لأي عملية باختطاف مقاطعة مؤقت النظام الحرج (`TIMER_IRQ = 0`).

صندوق `qet4_irq` يُشكّل القلب النقي لجدول المقاطعات في النواة:
1. **استئصال المتغيرات الخطرة:** تم استبدال الكود التقليدي القديم المعتمد على `static mut IRQ_TABLE` ببنية بيانات نقية مستقلة `IrqTable`.
2. **العزل والتغليف الصارم:** تُغلّف النواة هذا الجدول بداخل قفل التزامن المعطّل للمقاطعات `SpinlockIrq<IrqTable>` (من صندوق `qet4_sync`) لضمان انعدام سباق البيانات (`Data Races`).
3. **حماية مؤقت النظام المطلقة:** منع قطعي ومبرهن رياضياً لأي محاولة لتسجيل أو تعديل خط المقاطعة رقم `0` المخصص لمؤقت جدولة النواة.
4. **دورة حجب/فك حجب حتمية (Deterministic Masking Lifecycle):** حجب تلقائي لخط المقاطعة فور إطلاقه لحماية النظام من التراكم، وفك الحجب فقط عند استلام تأكيد صريح (`SYS_IRQ_ACK`) من برنامج التعريف في فضاء المستخدم.
5. **تنظيف تلقائي شامل (Ghost-Interrupt Mitigation):** عند إنهاء أي عملية، يوفر التابع `unregister_slot` قائمة صلبة ثابتة (`UnregisterResult`) لخطوط المقاطعات التي أصبحت يتيمة لتقوم النواة بحظرها عتادياً على الفور.

---

## 📐 المعمارية وتدفق البيانات (Architecture & Flow)

```mermaid
sequenceDiagram
    autonumber
    participant HW as Hardware (8259 PIC)
    participant Kernel as Qet4 Kernel (ISR)
    participant Table as IrqTable (qet4_irq)
    participant Driver as User-Space Driver

    Note over Table: Driver registers IRQ line
    Driver->>Kernel: sys_irq_register(irq=1, signal_bit=0b0010)
    Kernel->>Table: register(1, slot_id, 0b0010)
    Table-->>Kernel: Ok(()) [is_masked = false]
    
    Note over HW: Peripheral raises IRQ 1 (e.g. Keyboard)
    HW->>Kernel: CPU Interrupt Vector (IRQ 1)
    Kernel->>Table: on_interrupt(1)
    Note over Table: Auto-mask: is_masked = true
    Table-->>Kernel: Ok(IrqFired { slot, signal_bit })
    
    Kernel->>Driver: Deliver IPC Signal (signal_bit) & Wakeup
    Note over Driver: Driver reads device I/O ports
    Driver->>Kernel: sys_irq_ack(irq=1)
    Kernel->>Table: ack(1)
    Note over Table: Unmask: is_masked = false
    Table-->>Kernel: Ok(())
    Kernel->>HW: EOI (End of Interrupt) to PIC
```

---

## 🗂️ هيكلية الملفات (Crate Layout)

```
irq/
├── Cargo.toml               # تعريف الحزمة بدون أي مكتبات خارجية (Zero Dependencies)
├── rust-toolchain.toml      # تثبيت القناة: nightly-2025-03-02
├── .cargo/config.toml       # استهداف x86_64-unknown-linux-gnu
├── test.sh                  # تشغيل 13 اختبار وحدة نقية
├── kani.sh                  # تشغيل 5 براهين تحقق رياضية رسمية
├── pack.sh                  # تحزيم المجلد مع kernel/irq/mod.rs في irq.zip
├── MILESTONE.md             # وثيقة إنجاز Phase 29 ومطابقة المعايير
└── src/
    ├── lib.rs               # تصدير الواجهات + 13 اختبار وحدة + 5 براهين Kani
    ├── entry.rs             # بنية IrqEntry وحالة كل خط مقاطعة فردي
    ├── table.rs             # بنية IrqTable ومصفوفة [IrqEntry; 16] والعمليات
    └── error.rs             # تعداد الأخطاء الصريحة IrqError
```

---

## 🧱 البنى الرياضية والبيانات الأساسية (Core Structures)

### 1. مدخل المقاطعة: `IrqEntry`
ملف: [`irq/src/entry.rs`](file:///home/ameen/qtoom/qet4/irq/src/entry.rs)

```rust
#[derive(Clone, Copy, Debug)]
pub struct IrqEntry {
    /// رقم خانة العملية المستمعة في جدول العمليات (Sched Table Slot)
    pub slot: usize,
    /// قناع بتات الإشعار المُرسَل عند وقوع المقاطعة (Notification Bitmask)
    pub signal_bit: u64,
    /// هل هذا المدخل مسجّل لعملية نشطة؟
    pub is_registered: bool,
    /// هل المقاطعة محجوبة حتى يُرسَل ACK؟
    pub is_masked: bool,
}
```

* **الحالة الابتدائية الفارغة (`IrqEntry::empty()`):**
  - `slot = 0`
  - `signal_bit = 0`
  - `is_registered = false`
  - `is_masked = true` (تكون المقاطعة محجوبة دائماً حتى يُسجّل برنامج تعريف شرعي ويقوم بتفعيلها).

---

### 2. جدول المقاطعات النقي: `IrqTable`
ملف: [`irq/src/table.rs`](file:///home/ameen/qtoom/qet4/irq/src/table.rs)

مصفوفة خطية ثابتة الحجم تسع 16 خط مقاطعة، متوافقة بدقة مع مقاطعات متحكم PIC 8259 الثنائي:

```rust
pub const MAX_IRQS: usize = 16;
pub const TIMER_IRQ: usize = 0;

pub struct IrqTable {
    entries: [IrqEntry; MAX_IRQS],
}
```

#### الوظائف الرئيسية لـ `IrqTable`:
- **`empty() -> Self`:** بناء جدول فارغ محجوب بالكامل، خالي من أي مخصصات ديناميكية.
- **`register(&mut self, irq: usize, slot: usize, signal_bit: u64) -> Result<(), IrqError>`:**
  - يرفض فوراً `irq == TIMER_IRQ` بخطأ `TimerProtected`.
  - يرفض `irq >= MAX_IRQS` بخطأ `OutOfBounds`.
  - يرفض `signal_bit == 0` بخطأ `SignalBitZero`.
  - عند النجاح، يتم تعيين `is_registered = true` وفك الحجب `is_masked = false`.
- **`unregister_slot(&mut self, slot: usize) -> UnregisterResult`:**
  - يتم استدعاؤه تلقائياً عند إنهاء أو انهيار عملية خادمة (Driver Termination).
  - يمسح جميع المداخل المسجلة لصالح `slot`.
  - يُرجع كائن `UnregisterResult` يحوي مصفوفة `irqs: [u8; 16]` بعدد الخطوط المفرغة لتغلقها النواة عتادياً.
- **`on_interrupt(&mut self, irq: usize) -> Result<IrqFired, IrqError>`:**
  - يُستدعى داخل معالج المقاطعة في النواة (ISR).
  - يقوم تلقائياً بفرض الحجب `entry.is_masked = true` لمنع حدوث مقاطعة متداخلة أو تراكم إشارات.
  - يُرجع كائن `IrqFired { slot, signal_bit }` لإشعار المجدول بإيقاظ عملية الخادم.
- **`ack(&mut self, irq: usize) -> Result<(), IrqError>`:**
  - يُستدعى استجابة لنداء النظام `SYS_IRQ_ACK`.
  - يقوم بفك الحجب `entry.is_masked = false`، معلناً جاهزية القناة لاستقبال المقاطعة العتادية التالية.
- **دوال الاستعلام:** `is_registered(irq)` و `is_masked(irq)`.

---

### 3. منظومة الأخطاء الصريحة: `IrqError`
ملف: [`irq/src/error.rs`](file:///home/ameen/qtoom/qet4/irq/src/error.rs)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IrqError {
    /// محاولة تسجيل IRQ 0 (المؤقت) — محمي من الكرنل دائماً
    TimerProtected,
    /// رقم المقاطعة >= 16 (خارج نطاق PIC 8259)
    OutOfBounds,
    /// قناع الإشارة = 0 — لا معنى لمقاطعة بلا بت إشعار
    SignalBitZero,
    /// محاولة ack أو قراءة مقاطعة غير مسجلة
    NotRegistered,
}
```

---

## 🔒 الضمانات الأمنية ومصفوفة التحقق الرياضي (Formal Verification with Kani)

يحتوي الصندوق على 5 براهين تحقق رياضي بـ Kani في [`irq/src/lib.rs`](file:///home/ameen/qtoom/qet4/irq/src/lib.rs#L211-L324) تُثبت رياضياً استحالة خرق محددات الأمان في كل الحالات الممكنة (`kani::any()`):

| المعرف | اسم البرهان (Harness) | الخاصية الرياضية المبرهنة (Verified Invariant) |
|:---:|---|---|
| **I1** | `proof_timer_irq_strictly_protected` | استحالة تسجيل خط المقاطعة 0 لأي عملية، ويظل دائماً `TimerProtected`. |
| **I2** | `proof_irq_index_bounds` | رفض قطعي لجميع الفهارس خارج المجال `[0, 15]` بخطأ `OutOfBounds` دون أي فيض للذاكرة. |
| **I3** | `proof_unregister_cleanup` | خلو جدول المقاطعات التام من أي مدخل ينتمي للعملية المحذوفة بعد استدعاء `unregister_slot`. |
| **I4** | `proof_mask_unmask_cycle` | حتمية دورة المقاطعة: بعد `register` تكون غير محجوبة، بعد `on_interrupt` تُحجب حتماً، بعد `ack` تُفك حتماً. |
| **I5** | `proof_irq_channel_isolation` | العزل التام بين القنوات: إطلاق المقاطعة A وتعديلها لا يُغيّر حالة القناة B مطلقاً. |

---

## 🧪 اختبارات الوحدة (Unit Tests Suite)

يشتمل الصندوق على 13 اختبار وحدة شاملاً يغطي 100% من المسارات البرمجية:
1. `test_timer_irq_strictly_rejected`: رفض محاولة تسجيل IRQ 0 لمؤقت النظام.
2. `test_out_of_bounds_irq_rejected`: رفض أرقام المقاطعات 16 و 255.
3. `test_zero_signal_bit_rejected`: رفض قناع الإشارة الصفري.
4. `test_full_irq_lifecycle`: اختبار دورة الحياة الكاملة (Register -> Mask on Interrupt -> ACK -> Unmask).
5. `test_unregister_slot_clears_all`: تنظيف شامل لكل المقاطعات الخاصة بعملية ميتة.
6. `test_irq_channel_isolation`: التحقق من استقلالية القنوات وعدم تداخلها.
7. `test_ack_unregistered_rejected`: رفض إرسال ACK لمقاطعة غير مسجلة.
8. `test_on_interrupt_unregistered_rejected`: رفض معالجة مقاطعة غير مسجلة.
9. `test_on_interrupt_out_of_bounds`: رفض المقاطعات الخارجة عن الحدود.
10. `test_reregister_irq_updates_entry`: تحديث بيانات المقاطعة عند إعادة تسجيلها لعملية أخرى.
11. `test_empty_table_all_unregistered`: التحقق من أن الجدول المنشأ حديثاً محجوب وغير مسجل بالكامل.
12. `test_unregister_only_affects_target_slot`: التأكد من أن مسح خانة عملية لا يمس خانات العمليات الأخرى.
13. `test_repeated_interrupt_ack_cycle`: استقرار دورة المقاطعة المتكررة عبر عدة تكرارات.

---

## 🛠️ أوامر التشغيل والتحقق (CLI Operations)

```bash
# 1. تشغيل اختبارات الوحدة الـ 13
bash irq/test.sh

# 2. تشغيل براهين التحقق الرياضي Kani
bash irq/kani.sh

# 3. بناء الأرشيف المدمج مع ملف تكامل النواة kernel/irq/mod.rs
bash irq/pack.sh
```
