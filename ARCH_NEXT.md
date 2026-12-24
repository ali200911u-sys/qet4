# خطة التعديل المعماري — ARCH_NEXT

- **المكون المستهدف:** نداءات النظام، العتاد، والمقاطعات (System Calls, Hardware Devices & IRQ Subsystem — `core/src/syscall/` و `core/src/irq/`) — الدفعة 1
- **التاريخ:** 2026-11-24
- **الحالة:** جاهز للتنفيذ بواسطة المنفذ (Claude)

---

### [1] غياب تسجيل وتتبع مناطق الـ MMIO في مدير الذاكرة الافتراضية (MMIO VMA Tracking & Allocation Blindspot)
- **أين:** `core/src/syscall/device.rs` (الأسطر 57–137 في `sys_device_map_mmio`، والأسطر 222–262 في `sys_device_unmap_mmio`) و `core/src/syscall/irq.rs` (الأسطر 159–256 في `sys_dev_map`).
- **ما هو:**
  - عند قيام مشغل عتاد بربط مسجلات العتاد MMIO BAR في فضاء عناوينه عبر `sys_device_map_mmio` (Syscall 59) أو `sys_dev_map` (Syscall 17)، يتم فحص الصلاحيات وربط الصفحات في جدول الصفحات `cr3` عبر `map_page_in`، ولكن:
    1. لا يتم فحص التصادم مع مناطق الـ VMA المحجوزة مسبقاً في العملية عبر `crate::mm::vma::check_hint(&task.vma, virt_base, pages)`.
    2. لا يتم تسجيل هذه المنطقة إطلاقاً في مصفوفة مناطق الذاكرة الافتراضية `task.vma` الخاصة بالمهمة عبر `crate::mm::vma::vma_insert`.
    3. في `sys_device_unmap_mmio`: يتم إلغاء ربط الصفحات من جدول الصفحات دون فك تسجيلها أو استدعاء `vma_remove`.
- **الأثر:**
  - عمى كامل لمدير ذاكرة المستخدم: دوال التخصيص `sys_mmap` و `find_free_virt(&task.vma, ...)` تجهل تماماً وجود صفحات الـ MMIO في فضاء العناوين. إذا طلب المشغل حجز ذاكرة heap لاحقاً، يمكن لـ `find_free_virt` أن تعيد نفس العنوان الافتراضي لمسجلات العتاد! وعند قيام `sys_mmap` بتخصيص إطارات RAM وكتابتها أو ربطها فوق MMIO، تحدث كوارث تدميرية لمسجلات العتاد (Hardware Register Corruption / Bus Abort).
- **خطوات الحل المقترحة:**
  1. في `sys_device_map_mmio`: قبل الربط بـ `map_page_in`، التحقق من عدم تصادم `virt_base` عبر `crate::mm::vma::check_hint(&task.vma, virt_base, pages)`، وإدراج المنطقة في `task.vma` عبر `crate::mm::vma::vma_insert(&mut task.vma, crate::mm::vma::VmaRegion { virt_start: virt_base, page_count: pages, prot: crate::mm::vma::PROT_READ | crate::mm::vma::PROT_WRITE })`. وفي حال فشل `vma_insert` (امتلاء مصفوفة الـ VMAs) يُعاد `u64::MAX`.
  2. في `sys_device_unmap_mmio`: بعد فك ربط الصفحات عبر `unmap_page_in`، استدعاء `crate::mm::vma::vma_remove(&mut task.vma, virt, pages)` لتطهير فتحة الـ VMA وإتاحتها لإعادة الاستخدام.

---

### [2] انقطاع مسار المقاطعات السريعة عن معالجات العتاد الحقيقية (Disconnected Fast IRQ / Ghost Stub in IDT Dispatch)
- **أين:** `core/src/irq/direct.rs` (الأسطر 57–81 في `handle_irq_fast`) و `core/src/irq/mod.rs` (الأسطر 92–137 في `dispatch_irq`) و `core/src/arch/x86_64/idt.rs`.
- **ما هو:**
  - صُممت آلية المقاطعات السريعة المباشرة لمشغلات المستخدم `FAST_IRQ_TABLE` و `handle_irq_fast` لتحقيق زمن استجابة فائق السرعة $O(1)$ بلا أقفال (Req #8 و Req #40.2).
  - لكن في الواقع، دالة `handle_irq_fast` غير مستدعاة في أي مكان في النواة! فكافة معالجات المقاطعات في IDT (الأسطر 750–840 والأسطر 960–1032 في `idt.rs`) تستدعي `dispatch_irq(irq)` التي تتوجه حصراً إلى `IRQ_TABLE.lock().on_interrupt(irq)`. وحيث أن المشغل الذي استخدم `sys_irq_bind_fast` أو `sys_irq_bind_endpoint` تم تسجيله في `FAST_IRQ_TABLE` فقط وليس في `IRQ_TABLE`، فإن `dispatch_irq` تُسقط المقاطعة فورياً لعدم وجود مستمع في `IRQ_TABLE`.
- **الأثر:**
  - تعطل كامل وشلل لكافة المشغلات المعتمدة على `sys_irq_bind_fast` (Syscall 42) و `sys_irq_bind_endpoint` (Syscall 60)؛ فالمقاطعات العتادية الحقيقية لن تصل إلى المشغل أبداً.
- **خطوات الحل المقترحة:**
  1. في `core/src/irq/mod.rs` داخل دالة `dispatch_irq(irq)`: فحص `FAST_IRQ_TABLE[irq as usize]` أولاً قبل استشارة `IRQ_TABLE`.
  2. إذا كان الربط نشطاً (`b.active.load(core::sync::atomic::Ordering::Acquire)`):
     - إرسال `crate::arch::x86_64::apic::send_eoi()`.
     - حجب المقاطعة عتادياً `arch_mask_irq(irq)` إذا كانت مقاطعة سلكية تقليدية وليست MSI (`!b.is_msi.load(core::sync::atomic::Ordering::Relaxed)`).
     - إشعال بت التنبيه ذرياً في `task.notifications` للعملية المستهدفة عبر `fetch_or(bit, Ordering::Release)`.
     - إيقاظ المشغل مباشرة عبر `crate::sched::wake_task(slot)`.
     - العودة فوراً دون الحاجة لحيازة قفل `IRQ_TABLE.lock()`.

---

### [3] تجاوز نطاق قدرة المقاطعة واختطاف مقاطعات الأجهزة الأخرى (IRQ Cap Scope Bypass & Hijacking)
- **أين:** `core/src/syscall/device.rs` (الأسطر 158–162 في `sys_irq_bind_endpoint`) و `core/src/irq/direct.rs` (الأسطر 101–112 في `sys_irq_bind_fast`، والأسطر 141–145 في `register_user_irq_endpoint`).
- **ما هو:**
  - في `sys_irq_bind_endpoint` و `sys_irq_bind_fast`: يتم فحص الصلاحية عبر `sched::check_cap(caller_slot, CapType::Irq, CAP_READ)`، وهي دالة عامة تُعيد `true` إذا كانت العملية تملك **أي قدرة مقاطعة** دون التحقق من مطابقة الهدف `target == irq` عبر `lookup_cap_target`.
  - في `sys_irq_bind_fast`: يتم تخزين الربط في `FAST_IRQ_TABLE[vector]` دون التحقق مما إذا كان الفيكتور محجوزاً مسبقاً لعملية أخرى، مما يسمح بالكتابة فوقه ومصادرته.
  - في `register_user_irq_endpoint`: الفحص `cur_slot != 0 && cur_slot != task_slot` يفترض خطأً أن الخانة 0 تعني "غير محجوز"، بينما الخانة 0 في Qet4 تمثل عملية الإقلاع الحقيقية `init` (Root Task)، مما يسمح لأي عملية أخرى بالكتابة فوق مقاطعات الـ `init`.
- **الأثر:**
  - خرق أمني جسيم في عزل العتاد ونموذج الصلاحيات؛ يستطيع مشغل جهاز بسيط (مثل لوحة المفاتيح) ربط نفسه بمقاطعات التايمر، القرص، أو مقاطعات MSI لخوادم أخرى واختطاف إشاراتها.
- **خطوات الحل المقترحة:**
  1. استبدال `check_cap` بفحص صارم لـ `CapType::Irq` يتطابق مع رقم المقاطعة المطلوب (`target == irq_line` أو `target == irq_vector`) مع حق `CAP_READ` عبر `lookup_cap_target`.
  2. في `sys_irq_bind_fast`: التحقق من أن الخانة غير مفعلة (`!b.active.load(core::sync::atomic::Ordering::Acquire)`) أو مملوكة لنفس المستدعي (`b.target_task_slot.load(core::sync::atomic::Ordering::Relaxed) == caller_slot`) قبل تسجيلها، وإرجاع `u64::MAX` إذا كانت محجوزة لمشغل آخر.
  3. في `register_user_irq_endpoint`: الاعتماد على راية `b.active.load(core::sync::atomic::Ordering::Acquire)` للتحقق من الحجز بدلاً من فحص `cur_slot != 0`.

---

### [4] سباق منافذ العتاد في بيئة الأنوية المتعددة عند قراءة مساحة PCI (PCI Config Ports SMP Race on 0xCF8 / 0xCFC)
- **أين:** `core/src/drivers/pci.rs` (الأسطر 50–75 في `pci_config_read32`) و `core/src/syscall/device.rs` (الأسطر 200–220 في `sys_pci_config_read`).
- **ما هو:**
  - تُنفذ قراءة سجلات PCI Configuration Space عبر إرسال عنوان السجل أولاً إلى المنفذ `0xCF8` (Address Port) ثم قراءة القيمة من المنفذ `0xCFC` (Data Port).
  - يتم تنفيذ هذين الأمرين المتتاليين `out` و `in` دون حيازة أي قفل تزامن (`SpinlockIrq`).
- **الأثر:**
  - في بيئات SMP متعددة الأنوية (أو عند تخلل مقاطعة للقراءة)، تتداخل العمليات؛ فتقوم النواة A بكتابة عنوان جهاز في `0xCF8`، ثم تقوم النواة B بكتابة عنوان جهاز آخر في `0xCF8` قبل أن تقرأ النواة A من `0xCFC`. ينتج عن هذا قراءة النواة A لبيانات جهاز النواة B (Torn/Corrupted PCI Read)، مما يؤدي لتعريف BARs خاطئة، إفساد تكوين المشغلات، وتوجيه الـ MMIO إلى نطاقات عشوائية خطيرة في الذاكرة.
- **خطوات الحل المقترحة:**
  1. تعريف قفل عام `static PCI_LOCK: qet4_sync::SpinlockIrq<()>` في `core/src/drivers/pci.rs`.
  2. حيازة القفل `let _guard = PCI_LOCK.lock();` داخل `pci_config_read32` (أو أي دالة وصول لمنافذ PCI) لضمان أن عمليتي `out 0xCF8` و `in 0xCFC` وحدة ذرية لا تتجزأ وغير قابلة للتداخل عبر الأنوية أو المقاطعات.

---

### [5] تسريب روابط المقاطعات السريعة وحقنها في العمليات البديلة عند الموت (Fast IRQ Lifecycle & Cross-Process Injection on Task Termination)
- **أين:** `core/src/sched/mod.rs` (السطر 947 في `reap_dead_task`)، `core/src/irq/mod.rs` (الأسطر 65–74 في `unregister_slot`)، و `core/src/irq/direct.rs`.
- **ما هو:**
  - عند موت عملية مشغل، يقوم المجدول في `reap_dead_task` باستدعاء `crate::irq::unregister_slot(slot)` لإلغاء وحجب مقاطعات العملية.
  - لكن `unregister_slot` تنظف فقط جدول `IRQ_TABLE` التقليدي، وتتجاهل تماماً جدول `FAST_IRQ_TABLE`! تظل خانة المقاطعة في `FAST_IRQ_TABLE[vector]` في حالة `active = true` ومسجلة باسم `target_task_slot = slot`.
- **الأثر:**
  - عند إعادة تدوير الخانة `slot` وتعيينها لعملية جديدة لاحقة (Slot Recycling)، تستمر المقاطعات العتادية بالوصول إلى تلك الخانة، ويقوم معالج المقاطعة بإشعال بتات `notifications` في العملية الجديدة وإيقاظها عبثاً (Cross-Process Interrupt Injection & UAF)، مما يخرق العزل تماماً.
- **خطوات الحل المقترحة:**
  1. إضافة دالة `pub fn unregister_fast_irq_slot(slot: usize)` في `core/src/irq/direct.rs` تمر على عناصر `FAST_IRQ_TABLE` الـ 256، وإذا كان `target_task_slot == slot` و `active == true`، تقوم بتعطيل الربط ذرياً:
     `b.active.store(false, core::sync::atomic::Ordering::Release)` وتصفير الحقول، مع حجب خط المقاطعة عتادياً إن كان خطاً تقليدياً.
  2. استدعاء `crate::irq::direct::unregister_fast_irq_slot(slot)` داخل `reap_dead_task` في `core/src/sched/mod.rs` (أو ربطها ضمن `irq::unregister_slot`).

---

## معايير القبول (Acceptance Criteria)

- [ ] **المعيار [1]:** يتم فحص تصادم العناوين الافتراضية عبر `check_hint(&task.vma, ...)` وتسجيل نطاق الـ MMIO في `task.vma` عبر `vma_insert` عند استدعاء `sys_device_map_mmio`، ويتم فك تسجيله عبر `vma_remove` في `sys_device_unmap_mmio`.
- [ ] **المعيار [2]:** تقوم دالة توزيع المقاطعات العتادية `dispatch_irq` باستشارة `FAST_IRQ_TABLE` وتسليم إشعار المقاطعة وإيقاظ المشغل مباشرة دون انتظار أو إسقاط صامت للمقاطعات.
- [ ] **المعيار [3]:** التحقق من صلاحيات `CapType::Irq` في `sys_irq_bind_endpoint` و `sys_irq_bind_fast` مشروط بمطابقة الهدف `target == irq` عبر `lookup_cap_target`، مع منع الاستيلاء على المقاطعات المحجوزة مسبقاً والاعتماد على `active` بدلاً من `slot != 0`.
- [ ] **المعيار [4]:** حماية قراءة PCI Configuration Space في `pci_config_read32` بقفل `PCI_LOCK: SpinlockIrq<()>` لضمان ذرية دورة المنفذين `0xCF8`/`0xCFC` في بيئات SMP.
- [ ] **المعيار [5]:** استدعاء `unregister_fast_irq_slot` عند تنظيف العمليات الميتة في `reap_dead_task` لتعطيل روابط `FAST_IRQ_TABLE` العائدة للمهمة وتفادي حقن المقاطعات في العمليات اللاحقة.
