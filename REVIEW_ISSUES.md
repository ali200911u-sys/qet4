# مراجعة المتطلبات المعمارية - الدفعة 19 (Requirements #91 to #95)
## تحصين وتطوير مدير الذاكرة الافتراضية (VMM Higher-Half, SMP TLB & CoW)

تاريخ التحديث: 22 نوفمبر 2026  
الحالة: **جاهزة للتنفيذ والمراجعة (Ready for Implementation & Audit)**  
النطاق: `core/src/mm/vmm.rs` و `core/src/arch/x86_64/` (إدارة الذاكرة الافتراضية في نواة QOS / Qet4 Microkernel)

---

### الفهرس
1. [REQ-91: توسيع خريطة النصف العلوي DPM لتغطية 512GB كاملة عند الإقلاع (512GB Direct Physical Mapping in Boot Tables)](#req-91)
2. [REQ-92: تطهير مؤشرات المشي في جداول الصفحات عبر النصف العلوي DPM (Page Table Walker DPM Sanitization)](#req-92)
3. [REQ-93: محرك إبطال كاشات الـ TLB الموزع عبر الأنوية المتعددة (Lockless SMP TLB Shootdown Engine)](#req-93)
4. [REQ-94: محرك استنساخ العمليات والنسخ عند الكتابة الشامل (VMM Copy-on-Write Engine - CoW)](#req-94)
5. [REQ-95: إغلاق فضاء الذاكرة السفلي للنواة وعزل الـ Null Pointer (Complete Higher-Half Isolation & Ring 0 Null Guard)](#req-95)

---

<a name="req-91"></a>
### REQ-91: توسيع خريطة النصف العلوي DPM لتغطية 512GB كاملة عند الإقلاع (512GB Direct Physical Mapping in Boot Tables)
- **الهدف المعماري:**
  كسر قيد الـ 4GB المفروض في جداول إقلاع النواة داخل `core/src/arch/x86_64/boot.rs`؛ حيث تقتصر حلقة DPM حالياً على 4 مداخل فقط (0..4GB). يجب توسيع جدول `PDPT_DPM` ليعيّن كامل المداخل الـ 512 بصفحات 1GB ضخمة، لضمان أن كامل نطاق الذاكرة الفيزيائية المكتشفة (حتى 512GB) مربوط حتمياً في النصف العلوي الكانوني بمجرد تحميل `CR3`.
- **المواصفات التقنية والتعاقد:**
  1. **توسيع حلقة تعيين `PDPT_DPM`:**
     في `core/src/arch/x86_64/boot.rs:setup_page_tables()`:
     - استبدال الحلقة المحدودة:
       ```rust
       // القديم: 4 مداخل فقط (0..4GB)
       // for i in 0usize..4 { ... }
       
       // الجديد: 512 مدخلاً تغطي 0 .. 512GB بصفحات 1GB ضخمة
       for i in 0usize..512 {
           PDPT_DPM.0[i] = ((i as u64) << 30) | PRES | WRIT | HUGE;
       }
       ```
  2. **ربط المدخل في PML4:**
     - التأكد من أن `PML4.0[256]` يُشير إلى `PDPT_DPM` بكافة صلاحيات `PRES | WRIT`.
     - هذا يضمن أن أي عنوان فيزيائي `paddr` ضمن نطاق 512GB يرتبط حتمياً بالصيغة:
       $\text{virt} = \text{KERNEL\_DPM\_BASE} + \text{paddr} = \text{0xFFFF\_8000\_0000\_0000} + \text{paddr}$.
- **معايير القبول والتحقق:**
  - القدرة على الوصول لأي صفحة فيزيائية في النظام (سواء كانت في 8GB أو 64GB أو 256GB) عبر `phys_to_virt_ptr(paddr)` دون حدوث أي استثناء `#PF`.

---

<a name="req-92"></a>
### REQ-92: تطهير مؤشرات المشي في جداول الصفحات عبر النصف العلوي DPM (Page Table Walker DPM Sanitization)
- **الهدف المعماري:**
  القضاء التام على ثغرة فك إسناد المؤشرات الفيزيائية المباشرة داخل `core/src/mm/vmm.rs`؛ حيث تقوم دوال مثل `ensure_table` و `zero_frame` و `map_page` و `unmap_page` و `virt_to_phys` بتحويل العناوين الفيزيائية مباشرة إلى مؤشرات (`table_phys as *mut u64`)، مما يسبب انهيار النواة بـ `#PF` عند تخصيص جداول صفحات في الذاكرة العليا أو عند إلغاء الـ Identity Map السفلي.
- **المواصفات التقنية والتعاقد:**
  1. **تطهير دالة تصفير الإطارات (`zero_frame`):**
     - في `core/src/mm/vmm.rs:149`:
       ```rust
       unsafe fn zero_frame(phys: u64) {
           let ptr = crate::mm::phys_to_virt_ptr(phys);
           ptr::write_bytes(ptr, 0, PAGE_SIZE);
       }
       ```
  2. **تطهير دالة فحص الجداول الفارغة (`table_is_empty`):**
     - في `core/src/mm/vmm.rs:157`:
       ```rust
       unsafe fn table_is_empty(phys: u64) -> bool {
           let table = crate::mm::phys_to_virt_ptr(phys) as *const u64;
           for i in 0..512usize {
               if table.add(i).read_volatile() & PTE_PRESENT != 0 {
                   return false;
               }
           }
           true
       }
       ```
  3. **تطهير دالة ضمان وجود الجداول (`ensure_table`):**
     - في `core/src/mm/vmm.rs:282`:
       ```rust
       unsafe fn ensure_table(table_phys: u64, index: usize, flags: u64) -> Result<u64, &'static str> {
           let table = crate::mm::phys_to_virt_ptr(table_phys) as *mut u64;
           let entry = table.add(index).read_volatile();
           ...
       ```
  4. **تطهير دوال القراءة والربط والفك (`map_page_in`, `unmap_page_in`, `virt_to_phys`, `get_mapped_pte`, `create_user_address_space`):**
     - استبدال كافة عمليات فك إسناد العناوين الفيزيائية (`pml4_phys as *mut u64` و `(e4 & ADDR_MASK) as *mut u64` و `(e3 & ADDR_MASK) as *mut u64` و `(e2 & ADDR_MASK) as *mut u64`) بالدالة الآمنة `crate::mm::phys_to_virt_ptr(...) as *mut u64`.
- **معايير القبول والتحقق:**
  - خلو ملف `core/src/mm/vmm.rs` تماماً من أي تحويل مباشر `table_phys as *mut u64` بدون استخدام `phys_to_virt_ptr`.
  - نجاح ربط وفك ربط الصفحات وإنشاء فضاءات المستخدم عبر جداول تقع فوق 4GB دون أي انهيار.

---

<a name="req-93"></a>
### REQ-93: محرك إبطال كاشات الـ TLB الموزع عبر الأنوية المتعددة (Lockless SMP TLB Shootdown Engine)
- **الهدف المعماري:**
  حل مشكلة عدم اتساق كاشات الـ TLB بين الأنوية المتعددة في معالجات SMP؛ حيث يؤدي تعديل أو إلغاء ربط صفحة افتراضية (`unmap_page` أو `update_page_flags_in`) في النواة الحالية إلى بقاء الترجمة القديمة مخبأة في كاشات الأنوية الأخرى التي تشغل نفس العملية، مما يفتح ثغرات استخدام بعد التحرير صامتة (Silent Use-After-Free).
- **المواصفات التقنية والتعاقد:**
  1. **تعريف متجه مقاطعة إبطال الـ TLB:**
     - تخصيص متجه مقاطعة عالي الأولوية بين المعالجات:
       `pub const TLB_SHOOTDOWN_IPI_VECTOR: u8 = 0xFD;`
  2. **بنية طلب الإبطال الذري (Lockless Shootdown Request):**
     - تعريف بنية مشتركة:
       ```rust
       pub struct TlbShootdownRequest {
           pub target_cr3:  u64,           // عنوان فضاء العنونة المستهدف (0 = كل الفضاءات)
           pub virt_addr:   u64,           // العنوان الافتراضي المراد إبطاله (0 = flush كامل)
           pub pending_mask: AtomicU64,     // قناع بتات الأنوية التي لم تنفذ الإبطال بعد
       }
       ```
  3. **معالج مقاطعة IPI في `core/src/arch/x86_64/idt.rs`:**
     - عند استلام المقاطعة على الأنوية الثانوية (APs):
       - إذا كان `CR3` الحالي يطابق `target_cr3` أو كان `target_cr3 == 0`:
         - إذا كان `virt_addr == 0`: إعادة تحميل `CR3` لإبطال كلي.
         - وإلا: تنفيذ `invlpg [virt_addr]`.
       - خفض بت النواة في `pending_mask` عبر عملية ذرية وإرسال `EOI` للـ LAPIC.
  4. **تكامل الدالة مع `vmm.rs`:**
     - عند استدعاء `unmap_page(virt)` أو `unmap_huge_2mb_page`:
       - تنفيذ `invlpg` محلياً، ثم إذا كان عدد الأنوية النشطة > 1، بث مقاطعة IPI والانتظار الذري مع مهلة (Spinlock Timeout) لا تتجاوز 100 ميكروثانية.
- **معايير القبول والتحقق:**
  - إبطال كاشات الـ TLB في كافة الأنوية فور فك ربط أي صفحة ومنع قراءة أي بيانات قديمة عبر الأنوية المتوازية.

---

<a name="req-94"></a>
### REQ-94: محرك استنساخ العمليات والنسخ عند الكتابة الشامل (VMM Copy-on-Write Engine - CoW)
- **الهدف المعماري:**
  توفير آلية استنساخ فضاءات العنونة بكلفة صفرية (Zero-Copy Fork / Fast Address Space Cloning)، عبر مشاركة صفحات الذاكرة الفيزيائية الحالية كصفحات قراءة فقط تحمل راية `PTE_COW`، وتأجيل النسخ الفعلي حتى تحاول إحدى العمليتين الكتابة، مما يقلل استهلاك الرام ويسرع إطلاق العمليات بـ 100 ضعف.
- **المواصفات التقنية والتعاقد:**
  1. **دالة استنساخ فضاء العنونة (`clone_user_address_space`):**
     - في `core/src/mm/vmm.rs`:
       - إنشاء جذر `PML4` جديد للعملية الابن مع نسخ مدخلات النواة (`PML4[256]` و `PML4[511]`).
       - مسح كافة جداول صفحات المستخدم في النطاق `[USER_CODE_BASE, USER_SPACE_END)`:
         - لكل صفحة مستخدم موجودة:
           - إذا كانت الصفحة قابلة للكتابة (`PTE_WRITABLE=1`):
             - حذف راية `PTE_WRITABLE` وإضافة راية `PTE_COW (1 << 9)`.
             - زيادة عداد الإسناد الذري للإطار الفيزيائي:
               `crate::mm::frame_get(phys);`
             - رسم الصفحة في جدول الأب والابن بنفس الرايات الجديدة (`PTE_USER | PTE_COW | PTE_PRESENT`).
             - إبطال كاش TLB.
  2. **معالجة النسخ في معالج خطأ الصفحة `#PF` (`core/src/arch/x86_64/idt.rs`):**
     - عند حدوث `#PF` بسبب مخالفة حماية كتابة (`error_code.contains(PROTECTION_VIOLATION)` وسبب الخطأ كتابة):
       - فحص مدخل PTE للعنوان `cr2`:
         - إذا كان يحمل راية `PTE_COW`:
           - قراءة عداد الإسناد `refcount` للإطار الفيزيائي من `frame_meta`:
             - **الحالة أ (المالك الوحيد `refcount == 1`):** لا حاجة لنسخ الصفحة! إعادة راية `PTE_WRITABLE` فوراً ومسح راية `PTE_COW` وتحديث TLB والعودة.
             - **الحالة ب (أكثر من مالك `refcount > 1`):**
               1. تخصيص إطار فيزيائي جديد عبر `alloc_frame()`.
               2. نسخ 4096 بايت من الصفحة القديمة إلى الصفحة الجديدة عبر مؤشرات DPM.
               3. خفض عداد إسناد الإطار القديم (`frame_put`).
               4. رسم الإطار الجديد في جدول صفحات العملية الحالية مع رايات `PTE_USER | PTE_WRITABLE` ومسح `PTE_COW`.
               5. تحديث كاش TLB واستئناف التعليمة بسلاسة دون أن يشعر البرنامج بشيء.
- **معايير القبول والتحقق:**
  - نجاح استنساخ عملية ومشاركة صفحاتها دون استهلاك إضافي للرام.
  - نجاح عملية الفصل التلقائي وتخصيص إطار جديد فور محاولة الكتابة في أي من العمليتين دون تلف بيانات الأخرى.

---

<a name="req-95"></a>
### REQ-95: إغلاق فضاء الذاكرة السفلي للنواة وعزل الـ Null Pointer (Complete Higher-Half Isolation & Ring 0 Null Guard)
- **الهدف المعماري:**
  إتمام الانتقال إلى معمارية النصف العلوي الصارمة؛ حيث يتم حظر وصول النواة إلى أول 2MB من الذاكرة الفيزيائية والافتراضية (`0x0000_0000 .. 0x0020_0000`) بعد اكتمال مرحلة إقلاع الأنوية الثانوية (SMP Boot Trampoline)، لتحويل أي محاولة فك إسناد لمؤشر صفري (`NULL Pointer Dereference`) في Ring 0 إلى استثناء `#PF` فوري بدلاً من إفساد جداول مقاطعات BIOS أو الذاكرة السفلية بصمت.
- **المواصفات التقنية والتعاقد:**
  1. **حظر الصفحة الصفرية (Zero-Page Guard):**
     - في `core/src/arch/x86_64/boot.rs`:
       - بعد اكتمال مرحلة إقلاع SMP وتشغيل الأنوية كافة:
         - مسح مدخل الصفحة الأولى `PD_ID0.0[0] = 0;` (أو إزالة `PTE_PRESENT`).
         - إبطال كاش TLB للعنوان `0x0`.
  2. **الفصل التام بين فضاء المستخدم والنواة:**
     - النواة (Ring 0) تعمل وتصل لذاكرتها وبياناتها حصراً عبر النصف العلوي:
       - `0xFFFF_8000_0000_0000 .. 0xFFFF_8000_7FFF_FFFF` (خريطة DPM).
       - `0xFFFF_FF80_0000_0000 .. 0xFFFF_FFFF_FFFF_FFFF` (نافذة النواة ومكدساتها).
     - فضاء المستخدم (Ring 3) يقتصر حصراً على:
       - `0x8000_0000 .. 0xA000_0000` (الكود، الكومة، والمكدس).
     - أي مؤشر يمرر من المستخدم يحاول الوصول للنصف العلوي يُرفض فورا بـ `validate_user_buffer`.
- **معايير القبول والتحقق:**
  - حدوث انهيار فوري `#PF` متحكم به عند محاولة قراءة أو كتابة العنوان `0x0` في Ring 0 (إثبات حماية Null Pointer).
  - عزل تام وفصل كامل بين ذاكرة النواة ومساحة المستخدم.

---

### خريطة التدفق المعماري الشاملة لمدير الذاكرة الافتراضية المتقدم (الدفعة 19)

```mermaid
flowchart TD
    subgraph Boot_DPM ["1. اكتمال الـ DPM الكامل 512GB (REQ-91)"]
        PDPT_512["توسيع PDPT_DPM إلى 512 مدخلاً بصفحات 1GB"]
        PML4_256["ربط PML4[256] بالنصف العلوي 0xFFFF_8000_0000_0000"]
        PDPT_512 --> PML4_256
    end

    subgraph VMM_Walker_Sanitization ["2. تطهير مؤشرات الجداول (REQ-92)"]
        Paging_Walk["مشي جداول الصفحات PML4 → PDP → PD → PT"]
        DPM_PTR["تحويل كافة العناوين عبر phys_to_virt_ptr"]
        Safe_Walk["قراءة وكتابة الجداول بأمان مطلق في النصف العلوي دون #PF"]
        Paging_Walk --> DPM_PTR
        DPM_PTR --> Safe_Walk
    end

    subgraph SMP_TLB ["3. محرك إبطال الكاش الموزع (REQ-93)"]
        Unmap_Event["فك ربط أو تعديل صفحة unmap_page"]
        Local_Flush["إبطال TLB محلياً عبر invlpg"]
        IPI_Broadcast["بث مقاطعة IPI Vector 0xFD لكافة الأنوية"]
        Remote_Flush["إبطال الكاش في المعالجات الأخرى وتأكيد EOI"]
        
        Unmap_Event --> Local_Flush
        Local_Flush --> IPI_Broadcast
        IPI_Broadcast --> Remote_Flush
    end

    subgraph CoW_Subsystem ["4. النسخ عند الكتابة الشامل (REQ-94)"]
        Clone_Call["استنساخ فضاء العنونة clone_user_address_space"]
        Set_RO_COW["وسم الصفحات بـ Read-Only + PTE_COW وزيادة refcount"]
        Page_Fault{"محاولة كتابة في صفحة CoW"}
        Ref_Check{"refcount == 1 ؟"}
        Restore_Direct["إعادة PTE_WRITABLE فوراً دون نسخ"]
        Alloc_Copy["تخصيص إطار جديد ونسخ 4096 بايت وخفض العداد القديم"]

        Clone_Call --> Set_RO_COW
        Set_RO_COW --> Page_Fault
        Page_Fault --> Ref_Check
        Ref_Check -- "نعم (مالك وحيد)" --> Restore_Direct
        Ref_Check -- "لا (مشترك)" --> Alloc_Copy
    end

    subgraph Isolation_Security ["5. تحصين المؤشر الصفري (REQ-95)"]
        SMP_Ready["اكتمال إقلاع الأنوية الثانوية"]
        Unmap_Zero["إلغاء ربط الصفحة الأولى 0x0 وتفعيل حارس Null Pointer"]
        SMP_Ready --> Unmap_Zero
    end

    PML4_256 --> DPM_PTR
    Safe_Walk --> Unmap_Event
    Safe_Walk --> Clone_Call
    Safe_Walk --> SMP_Ready
```
