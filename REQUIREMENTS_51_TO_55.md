# وثيقة المطاليب المعمارية والهندسية لنواة Qet4 / Tamra OS (المرحلة 1: المطاليب #51 إلى #55 — حزمة التحصين والموثوقية العتادية للبوتلودر)

تاريخ الاعتماد: 2026-11-22  
المعيار الهندسي: UEFI 2.10 Enterprise Boot Specification, ACPI 6.5 Spec & Limine Protocol v6  
الحالة: جاهز للتنفيذ البرمجي المباشر (Implementation Blueprint)

---

## المطلب المعماري #51: التحميل المرن للنواة في أي موضع فيزيائي حر وإلغاء فرض النطاق الجامد `[1MB, 4MB)` (Relocatable Kernel Dynamic Placement & Physical Relocation Fallback)

- **الموقع المستهدف في الكود:**
  - [`bootloader/src/elf.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/elf.rs)
  - [`bootloader/core/src/lib.rs`](file:///home/ameen/qtoom/qet4/bootloader/core/src/lib.rs)
  - [`abi/src/boot.rs`](file:///home/ameen/qtoom/qet4/abi/src/boot.rs)
- **التصنيف المعماري:** Memory Allocation Safety / Kernel Relocation Subsystem / Hardware Fault Prevention
- **الأولوية والأثر (Impact):** حرجة ونقص حقيقي مانع للإقلاع (Critical / Real Boot Blocker) — يقضي على انهيار الإقلاع الحتمي على الحواسيب المحمولة والمكتبية التي يحجز الفيرموير فيها مساحات داخل نطاق `[1MB, 4MB)`.
- **المرجع الهندسي القياسي:** معيار مواصفات UEFI Specification §7.2 (`AllocatePages`) ومعمارية Limine/Linux Relocatable Kernel Protocol؛ حيث لا يجوز للبوتلودر افتراض أن العنوان الفيزيائي المنصوص عليه في ELF متاح دائماً، بل يمتلك آلية تراجع (Fallback) لحجز إطارات في أي موضع فيزيائي حر متاح عبر `AllocateAnyPages`، وتمرير إزاحة التحميل الفعلية `kernel_phys_base` إلى بنية الإقلاع `BootInfo`.

### التحليل الفني والتصميم الهندسي المفصل
في كود البوتلودر الحالي:
1. في [`bootloader/core/src/lib.rs:156-175`](file:///home/ameen/qtoom/qet4/bootloader/core/src/lib.rs#L156-L175):
   ```rust
   if p_paddr < KERNEL_AREA_START { return Err("segment physical address below 1MB"); }
   if seg_end_in_mem > KERNEL_AREA_END { return Err("segment writes beyond kernel area (32MB)"); }
   ```
2. في [`bootloader/src/elf.rs:200-217`](file:///home/ameen/qtoom/qet4/bootloader/src/elf.rs#L200-L217):
   ```rust
   let alloc_status = ((*boot_sv).allocate_pages)(
       crate::uefi_types::AllocateType::AllocateAddress,
       2, // EfiLoaderData
       pages,
       &mut phys_addr,
   );
   if alloc_status != 0 {
       return Err("allocate_pages failed: physical memory range [1MB, 4MB) not available");
   }
   ```
3. **الخلل الحقيقي القاتل:**
   - في أجهزة الحواسيب الحقيقية (ولا سيما حواسيب Lenovo ThinkPad و Dell Latitude و HP المزودة بمعالجات Intel Iris أو AMD Ryzen APU)، تقوم لوحات الأم بحجز عدة ميجابايتات داخل نطاق `[1MB, 4MB)` لخدمات SMM أو ACPI NVS أو بافرات الإدخال المبكرة.
   - عند محاولة حجز العنوان المحدد جامداً عبر `AllocateAddress`، يرفض الفيرموير الطلب فوراً برمز خطأ `EFI_NOT_FOUND` (0x8000_0000_0000_000E).
   - النتيجة: يطبع البوتلودر رسالة الخطأ القاتلة ويتجمد الجهاز بالكامل دون القدرة على إقلاع النواة إطلاقاً!
4. **الحل المعماري المتين:**
   - المحاولة الأولى: طلب العنوان الفيزيائي المطلوب عبر `AllocateAddress`.
   - آلية التراجع (Relocation Fallback): في حال فشل الحجز عند العنوان المحدد، يقوم البوتلودر فوراً بطلب حجز الصفحات في أي عنوان فيزيائي حر متاح عبر نمط `AllocateType::AllocateAnyPages`.
   - حساب إزاحة النقل: `relocation_delta = allocated_paddr - original_paddr`.
   - تسجيل العنوان الفيزيائي الفعلي لنقطة بداية كود النواة `boot_info.kernel_phys_base` وتمريره لجدول الصفحات الكانوني للنواة.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// bootloader/src/elf.rs
pub unsafe fn allocate_kernel_segment_flexible(
    boot_sv:  *mut EfiBootServices,
    paddr:    u64,
    pages:    u64,
) -> Result<u64, &'static str> {
    // 1. المحاولة المباشرة: الحجز عند العنوان الفيزيائي المحدد
    let mut target_addr = paddr;
    let status = ((*boot_sv).allocate_pages)(
        AllocateType::AllocateAddress,
        2, // EfiLoaderData
        pages,
        &mut target_addr,
    );

    if status == EFI_SUCCESS {
        return Ok(target_addr);
    }

    // 2. آلية التراجع الذكية: الفيرموير حجز النطاق، نطلب حجزاً في أي مكان حر
    crate::serial_print("[elf] Notice: paddr occupied, using AllocateAnyPages relocation...\r\n");
    let mut any_addr: u64 = 0;
    let fallback_status = ((*boot_sv).allocate_pages)(
        AllocateType::AllocateAnyPages,
        2, // EfiLoaderData
        pages,
        &mut any_addr,
    );

    if fallback_status == EFI_SUCCESS && any_addr != 0 {
        crate::serial_print("[elf] Relocated kernel segment to: 0x");
        // طباعة العنوان الفيزيائي الجديد في السجل
        Ok(any_addr)
    } else {
        Err("FATAL: Out of physical memory, cannot allocate kernel segment anywhere")
    }
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. تحديث دالة `allocate_pages` في `bootloader/src/elf.rs` لاستخدام نمط التراجع المرن `AllocateAnyPages`.
2. إضافة حقل `kernel_phys_base` في هيكل [`abi/src/boot.rs`](file:///home/ameen/qtoom/qet4/abi/src/boot.rs).
3. تحديث فحص `bootloader/core/src/lib.rs` ليسمح بالعناوين المنقولة ديناميكياً.

---

## المطلب المعماري #52: التفاوض على دقة الشاشة الأصلية للوحة العرض ودعم معيار EDID (Native Display Resolution Negotiation & EDID Timing Auto-Detection)

- **الموقع المستهدف في الكود:**
  - [`bootloader/src/gop.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/gop.rs)
  - [`bootloader/src/uefi_types.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/uefi_types.rs)
  - [`abi/src/boot.rs`](file:///home/ameen/qtoom/qet4/abi/src/boot.rs)
- **التصنيف المعماري:** Video Subsystem / Hardware Display Probing / EDID Protocol Integration
- **الأولوية والأثر (Impact):** عالية وخلل مرئي حقيقي (High / Display Quality & Usability) — يقضي تماماً على تشوه النصوص وتمدد الصورة بنسبة 4:3 على الشاشات العريضة والشاشات الحديثة بدقات Full HD و 4K.
- **المرجع الهندسي القياسي:** مواصفات UEFI 2.10 Specification §12.9 (`EFI_EDID_ACTIVE_PROTOCOL` & `EFI_EDID_DISCOVERED_PROTOCOL`) ومعايير VESA EDID 1.4؛ حيث يستعلم المحمل عن بيانات EDID للتعرف على دقة البكسلات الفيزيائية للوحة الشاشة الموصولة واختيار نمط GOP المطابق لها تماماً.

### التحليل الفني والتصميم الهندسي المفصل
في الكود الحالي في [`bootloader/src/gop.rs:127-138`](file:///home/ameen/qtoom/qet4/bootloader/src/gop.rs#L127-L138):
```rust
// الأفضلية: 1024×768 أولاً
if w == 1024 && h == 768 && !found_preferred {
    chosen_mode = m;
    found_preferred = true;
}
```
1. **الخلل الحقيقي والجمود:**
   - كود البوتلودر يجبر الشاشة على دقة `1024x768` (وهي دقة قديمة جداً بنسبة أبعاد 4:3 مخصصة لشاشات الـ CRT الكلاسيكية).
   - عند تشغيل النظام على شاشة عريضة حديثة (مثل شاشات اللابتوب 16:9 بدقة 1920×1080، أو شاشات 1440p أو 4K)، تقوم بطاقة الشاشة أو الشاشة نفسها بتمديد ومط البكسلات أفقياً (Aspect Ratio Distortion).
   - تصبح الخطوط ممطوطة، والأيقونات مشوهة، والنصوص ضبابية ترهق العين، مع هدر أكثر من 60% من مساحة الشاشة الحقيقية!
2. **الحل المعماري والتصميم المقترح:**
   - **الاستعلام عن بروتوكول EDID:**
     استدعاء `LocateProtocol` للبحث عن `EFI_EDID_ACTIVE_PROTOCOL` (GUID: `BD8C1056-9F36-44ec-92A8-A6337F817986`).
   - **قراءة الدقة الأصلية (Preferred Timing):**
     قراءة واصف التوقيت التفصيلي الأول (Detailed Timing Descriptor 1 عند الإزاحة 54 بايت في كتل EDID) لحساب دقة الشاشة الأصلية (مثل `1920x1080`).
   - **المطابقة التلقائية مع أنماط GOP:**
     مسح كافة أنماط GOP واختيار النمط الذي يطابق الدقة الأصلية للشاشة بألوان 32-bit.
   - **دعم التجاوز عبر ملف الإعدادات (`qet4.cfg`):**
     إذا حدد المستخدم خياراً مثل `RESOLUTION=1920x1080` أو `RESOLUTION=native`، يتم تطبيقه تلقائياً.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// bootloader/src/gop.rs
pub const EFI_EDID_ACTIVE_PROTOCOL_GUID: EfiGuid = EfiGuid {
    data1: 0xBD8C1056,
    data2: 0x9F36,
    data3: 0x44EC,
    data4: [0x92, 0xA8, 0xA6, 0x33, 0x7F, 0x81, 0x79, 0x86],
};

#[repr(C)]
pub struct EfiEdidProtocol {
    pub size_of_edid: u32,
    pub edid:         *const u8,
}

/// استخراج الدقة الفيزيائية الأصلية من مصفوفة EDID (Detailed Timing Descriptor 1)
pub unsafe fn parse_edid_native_resolution(edid_ptr: *const u8, size: u32) -> Option<(u32, u32)> {
    if edid_ptr.is_null() || size < 128 { return None; }
    let raw = core::slice::from_raw_parts(edid_ptr, 128);

    // فحص ترويسة EDID الثابتة (00 FF FF FF FF FF FF 00)
    if raw[0..8] != [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00] {
        return None;
    }

    // Detailed Timing Descriptor 1 يقع عند الإزاحة 54
    let dtd = &raw[54..72];
    let pixel_clock = u16::from_le_bytes([dtd[0], dtd[1]]);
    if pixel_clock == 0 { return None; } // ليس واصف توقيت صالح

    // العرض الأفقي: 8 بتات سفلية من dtd[2]، و 4 بتات علوية من dtd[4] (bits 7..4)
    let h_active = (dtd[2] as u32) | (((dtd[4] >> 4) as u32) << 8);
    // الارتفاع الرأسي: 8 بتات سفلية من dtd[5]، و 4 بتات علوية من dtd[7] (bits 7..4)
    let v_active = (dtd[5] as u32) | (((dtd[7] >> 4) as u32) << 8);

    if h_active >= 640 && v_active >= 480 {
        Some((h_active, v_active))
    } else {
        None
    }
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. تعريف `EFI_EDID_ACTIVE_PROTOCOL` في `bootloader/src/uefi_types.rs`.
2. دمج محلل `parse_edid_native_resolution` داخل `locate_framebuffer`.
3. إعطاء الأولوية القصوى لدقة الشاشة الأصلية المستخرجة من EDID قبل أي خيار افتراضي.

---

## المطلب المعماري #53: أولوية معيار ACPI 2.0+ XSDT والتحقق الصارم من مجاميع التحقق لـ RSDP (ACPI 2.0+ XSDT Prioritization, 64-bit Pointers & RSDP Checksum Verification)

- **الموقع المستهدف في الكود:**
  - [`bootloader/src/main.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/main.rs)
  - [`bootloader/src/uefi_types.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/uefi_types.rs)
  - [`core/src/arch/x86_64/acpi.rs`](file:///home/ameen/qtoom/qet4/core/src/arch/x86_64/acpi.rs)
- **التصنيف المعماري:** ACPI Architecture / Hardware Topology Safety / 64-Bit Table Addressing
- **الأولوية والأثر (Impact):** حرجة وخطر حقيقي على الخوادم والعتاد الحديث (Critical / Server Hardware Crash Prevention) — يمنع سقوط النواة وتلف قراءة جداول MADT/MCFG عند وقوع جداول ACPI فوق حاجز الـ 4GB.
- **المرجع الهندسي القياسي:** مواصفات ACPI 6.5 Specification §5.2.5 (`Root System Description Pointer - RSDP`)؛ حيث يفرض المعيار استخدام جدول `XSDT` ذي المؤشرات الفيزيائية بعرض 64-bit على كافة أنظمة 64-bit الحديثة، وحظر الاعتماد على جدول `RSDT` ذي المؤشرات بعرض 32-bit إلا كبديل رجعي (Fallback)، والتحقق من صحة المجموع التراكمي (Checksum) لكتلة البيانات قبل استعمالها.

### التحليل الفني والتصميم الهندسي المفصل
في الكود الحالي في [`bootloader/src/main.rs:357-376`](file:///home/ameen/qtoom/qet4/bootloader/src/main.rs#L357-L376):
```rust
for i in 0..table_count {
    let entry = &*tables.add(i);
    if entry.vendor_guid == EFI_ACPI_20_TABLE_GUID || entry.vendor_guid == ACPI_TABLE_GUID {
        let ptr = entry.vendor_table as *const u8;
        if !ptr.is_null() {
            let sig = core::slice::from_raw_parts(ptr, 8);
            if sig == b"RSD PTR " {
                return entry.vendor_table as u64;
            }
        }
    }
}
```
1. **القصور التقني القاتل:**
   - الدالة تفحص الشرط عبر `||` وترجع عند **أول تطابق**.
   - معظم نسخ الفيرموير تضع جدول `ACPI_TABLE_GUID` (القديم ACPI 1.0) أولاً في مصفوفة الجداول لضمان التوافقية القديمة.
   - بالتالي يعيد البوتلودر جدول ACPI 1.0 ذو مؤشر 32-bit (`RSDT`) ويتجاهل كلياً جدول ACPI 2.0+ الحديث (`XSDT`).
   - في الخوادم والأجهزة ذات الذاكرة الضخمة (>4GB)، يضع الفيرموير جداول المقاطعات `MADT` وتهيئة PCIe `MCFG` في عناوين فيزيائية تقع فوق 4GB (مثلاً `0x1_2000_0000`).
   - جدول `RSDT` ذو الـ 32-bit يعجز عن تمثيل هذه العناوين ويقوم الفيرموير باقتطاعها أو تصفيرها، مما يؤدي إلى فشل النواة في اكتشاف المعالجات وتوقف المقاطعات وتجمد النظام!
2. **غياب فحص مجموع التحقق (Checksum Omission):**
   - الكود يكتفي بفحص التوقيع `RSD PTR ` ولا يتحقق إطلاقاً من مجموع الـ Checksum.
   - في حال حدوث أي تلوث في الذاكرة أو عيب في الفيرموير، يتم تمرير هيكل تالف إلى النواة مما يسبب `#GP` أو `#PF` فوري.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// bootloader/src/main.rs
pub unsafe fn find_acpi_rsdp_hardened(st: *mut EfiSystemTable) -> u64 {
    let table_count = (*st).number_of_table_entries as usize;
    let tables      = (*st).configuration_table;

    // المرور الأول (Pass 1): البحث الحصري عن ACPI 2.0+ (XSDT 64-bit)
    for i in 0..table_count {
        let entry = &*tables.add(i);
        if entry.vendor_guid == EFI_ACPI_20_TABLE_GUID {
            let ptr = entry.vendor_table as *const u8;
            if validate_rsdp_structure(ptr, true) {
                crate::serial_print("[acpi] Found valid ACPI 2.0+ RSDP (XSDT prioritized)\r\n");
                return entry.vendor_table as u64;
            }
        }
    }

    // المرور الثاني (Pass 2): التراجع إلى ACPI 1.0 (RSDT 32-bit) في حال غياب المعيار الحديث فقط
    for i in 0..table_count {
        let entry = &*tables.add(i);
        if entry.vendor_guid == ACPI_TABLE_GUID {
            let ptr = entry.vendor_table as *const u8;
            if validate_rsdp_structure(ptr, false) {
                crate::serial_print("[acpi] Warning: Falling back to legacy ACPI 1.0 RSDP\r\n");
                return entry.vendor_table as u64;
            }
        }
    }

    0
}

/// التحقق الدقيق من توقيع ومجاميع تحقق RSDP وفق مواصفات ACPI 6.5
unsafe fn validate_rsdp_structure(ptr: *const u8, is_v2: bool) -> bool {
    if ptr.is_null() { return false; }

    // 1. فحص التوقيع "RSD PTR "
    let sig = core::slice::from_raw_parts(ptr, 8);
    if sig != b"RSD PTR " { return false; }

    // 2. فحص مجموع التحقق لـ ACPI 1.0 (أول 20 بايت يجب أن يكون مجموعها mod 256 == 0)
    let v1_slice = core::slice::from_raw_parts(ptr, 20);
    let sum_v1: u8 = v1_slice.iter().fold(0u8, |acc, &x| acc.wrapping_add(x));
    if sum_v1 != 0 { return false; }

    // 3. إذا كان ACPI 2.0+: فحص المجموع الموسع للـ 36 بايت كاملة والتأكد من revision >= 2
    if is_v2 {
        let revision = *ptr.add(15);
        if revision < 2 { return false; }

        let v2_slice = core::slice::from_raw_parts(ptr, 36);
        let sum_v2: u8 = v2_slice.iter().fold(0u8, |acc, &x| acc.wrapping_add(x));
        if sum_v2 != 0 { return false; }
    }

    true
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. استبدال دالة `find_rsdp` بـ `find_acpi_rsdp_hardened` في `bootloader/src/main.rs`.
2. إعطاء الأولوية المطلقة لـ `EFI_ACPI_20_TABLE_GUID` للوصول إلى مؤشرات XSDT بعرض 64-bit.
3. تفعيل فحص الـ Checksum على مستويي ACPI 1.0 و 2.0.

---

## المطلب المعماري #54: الفحص الاستباقي لمعمارية المعالج ومصفوفة قدرات CPUID قبل القفز (Bootloader CPUID Pre-Flight Verification & `MAXPHYADDR` Detection)

- **الموقع المستهدف في الكود:**
  - [`bootloader/src/main.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/main.rs)
  - [`bootloader/core/src/lib.rs`](file:///home/ameen/qtoom/qet4/bootloader/core/src/lib.rs)
  - [`abi/src/boot.rs`](file:///home/ameen/qtoom/qet4/abi/src/boot.rs)
- **التصنيف المعماري:** CPU Architecture Validation / Hardware Capability Discovery / Triple-Fault Mitigation
- **الأولوية والأثر (Impact):** حرجة ونقص حقيقي في التشخيص (Critical / Silent Reboot Prevention) — يمنع الدخول في حلقات إعادة التشغيل الصامتة (Silent Triple Fault) إذا كانت الميزات العتادية الأساسية معطلة في الـ BIOS، ويكتشف الحد الأقصى لعرض العناوين الفيزيائية `MAXPHYADDR`.
- **المرجع الهندسي القياسي:** معمارية Intel 64 and IA-32 Architectures Software Developer’s Manual (Volume 2A: CPUID) و AMD64 Architecture Programmer’s Manual؛ حيث يفرض المعيار على محمل الإقلاع فحص مصفوفة التعليمات الإلزامية (Long Mode, NX-bit, CMPXCHG16B, RDTSC, Invariant TSC) وكشف عرض الناقل الفيزيائي `MAXPHYADDR` (عبر `CPUID.80000008H:EAX[7:0]`) قبل تمكين بتات جداول الصفحات لتفادي توليد استثناء `#GP` غير قابل للإصلاح.

### التحليل الفني والتصميم الهندسي المفصل
1. **خطر الانهيار الصامت (Silent Crash):**
   - في بعض الأجهزة والبيئات الافتراضية، تكون خاصية Execute-Disable (NX-bit) معطلة في خيارات BIOS/UEFI، أو لا تدعم بيئة المحاكي تعليمة المقارنة والتبديل الذرية المزدوجة `CMPXCHG16B`.
   - عندما تقفز النواة وتشرع في تمكين بت `EFER.NXE` أو تنفيذ تعليمات القفل الذري، يولد المعالج فوراً استثناء كود غير صالح `#UD` أو خطأ حماية عامة `#GP`.
   - وحيث إن النواة لم تُهيئ بعد جدول المقاطعات IDT أو شاشة العرض، يدخل المعالج فوراً في Triple Fault ويعيد تشغيل الجهاز في جزء من الثانية دون أي رسالة توضيحية للمستخدم أو المطور!
2. **خطر تجاوز حدود العنونة الفيزيائية `MAXPHYADDR`:**
   - يختلف عرض ناقل العناوين الفيزيائي بين المعالجات (مثلاً 36 بت = 64GB على بعض المعالجات القديمة، 39 بت = 512GB، 48 بت = 256TB، أو 52 بت على أحدث معالجات Xeon/EPYC).
   - إذا حاول مخصص الذاكرة PMM أو جدول الصفحات وضع بتات في خانات تتجاوز `MAXPHYADDR` (كوضع علامات محجوزة)، يولد المعالج فوراً خطأ صفحة `#PF` مع كود خطأ حجز البت المحجوز (Reserved Bit Violation).
3. **التصميم المعماري المقترح:**
   - فحص استباقي شامل عبر `CPUID` قبل استدعاء `ExitBootServices`:
     1. `CPUID.80000001H:EDX[29]` ← Long Mode (LM)
     2. `CPUID.80000001H:EDX[20]` ← No-Execute Page Protection (NX/XD)
     3. `CPUID.01H:ECX[13]` ← CMPXCHG16B (ضروري للعمليات الذرية 128-bit)
     4. `CPUID.80000007H:EDX[8]` ← Invariant TSC
     5. `CPUID.80000008H:EAX[7:0]` ← استخراج عرض `MAXPHYADDR` الفعلي بالبت.
   - في حال غياب أي ميزة إلزامية، يطبع البوتلودر رسالة واضحة وصريحة على شاشة UEFI ويقف بأمان تام.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// bootloader/src/main.rs
pub struct CpuCapabilities {
    pub max_phy_addr:  u8,
    pub has_nx:        bool,
    pub has_cmpxchg16: bool,
    pub has_inv_tsc:   bool,
}

pub unsafe fn verify_cpu_preflight(st: *mut EfiSystemTable) -> Result<CpuCapabilities, &'static str> {
    // 1. فحص دعم Long Mode و NX-bit عبر الدالة الموسعة 0x8000_0001
    let (eax, _, _, edx) = raw_cpuid(0x8000_0001, 0);
    let has_long_mode = (edx & (1 << 29)) != 0;
    let has_nx        = (edx & (1 << 20)) != 0;

    if !has_long_mode {
        return Err("FATAL: CPU does not support 64-bit Long Mode!");
    }
    if !has_nx {
        return Err("FATAL: CPU does not support NX/XD bit (enable No-Execute in BIOS)!");
    }

    // 2. فحص دعم CMPXCHG16B عبر الدالة القياسية 0x01
    let (_, _, ecx, _) = raw_cpuid(0x01, 0);
    let has_cmpxchg16 = (ecx & (1 << 13)) != 0;
    if !has_cmpxchg16 {
        return Err("FATAL: CPU does not support atomic CMPXCHG16B instruction!");
    }

    // 3. فحص Invariant TSC عبر الدالة 0x8000_0007
    let (_, _, _, edx7) = raw_cpuid(0x8000_0007, 0);
    let has_inv_tsc = (edx7 & (1 << 8)) != 0;

    // 4. استخراج الحد الأقصى لعرض العناوين الفيزيائية MAXPHYADDR
    let (max_ext, _, _, _) = raw_cpuid(0x8000_0000, 0);
    let max_phy_addr = if max_ext >= 0x8000_0008 {
        let (eax8, _, _, _) = raw_cpuid(0x8000_0008, 0);
        (eax8 & 0xFF) as u8
    } else {
        36u8 // القيمة القياسية الافتراضية للمعالجات الكلاسيكية
    };

    Ok(CpuCapabilities {
        max_phy_addr,
        has_nx,
        has_cmpxchg16,
        has_inv_tsc,
    })
}

#[inline(always)]
unsafe fn raw_cpuid(leaf: u32, sub_leaf: u32) -> (u32, u32, u32, u32) {
    let mut eax = leaf;
    let mut ebx: u32;
    let mut ecx = sub_leaf;
    let mut edx: u32;
    core::arch::asm!(
        "cpuid",
        inout("eax") eax,
        out("ebx") ebx,
        inout("ecx") ecx,
        out("edx") edx,
        options(nostack, preserves_flags)
    );
    (eax, ebx, ecx, edx)
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. دمج فحص `verify_cpu_preflight` في بداية `boot_main` في `bootloader/src/main.rs`.
2. تمرير `max_phy_addr` إلى [`abi/src/boot.rs`](file:///home/ameen/qtoom/qet4/abi/src/boot.rs) لإرشاد PMM و VMM.
3. حماية النظام بنسبة 100% من الانهيارات الصامتة الناتجة عن إعدادات BIOS المعطوبة.

---

## المطلب المعماري #55: سجل تشخيص الإقلاع الدائم في قسم ESP وبافر التتبع المبكر (Persistent Boot Diagnostic Log & Early Serial Panic Recorder)

- **الموقع المستهدف في الكود:**
  - [`bootloader/src/main.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/main.rs)
  - [`bootloader/src/uefi_types.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/uefi_types.rs)
  - [`abi/src/boot.rs`](file:///home/ameen/qtoom/qet4/abi/src/boot.rs)
- **التصنيف المعماري:** Diagnostic Subsystem / Crash Telemetry / Persistent Early Logging
- **الأولوية والأثر (Impact):** عالية وضرورة تشخيصية قصوى (High / Telemetry & Troubleshooting) — ينهي مشكلة الشاشة السوداء المجهولة على الأجهزة الحقيقية، عبر كتابة أسباب الفشل وتفاصيل العتاد في ملف نصي دائم على قرص الـ ESP قبل توقف الجهاز.
- **المرجع الهندسي القياسي:** معايير محملات الإقلاع المتقدمة (GRUB Boot Log و systemd-boot Telemetry)؛ حيث يتم توثيق كافة مراحل الإقلاع وأزمنتها بدقة، وتسجيل أي خطأ قاتل في ملف دائم `\EFI\qet4\boot.log` على قسم النظام، وتمرير بافر السجل الأولي إلى مساحة سجلات النواة `KLOG` لمواصلة التتبع.

### التحليل الفني والتصميم الهندسي المفصل
في الكود الحالي:
1. عند حدوث أي خطأ حرج (مثل: عدم العثور على `qet4.elf`، فشل `GetMemoryMap`، عدم كفاية الذاكرة، أو فشل `ExitBootServices`):
   - يقوم البوتلودر بالطباعة على المنفذ التسلسلي COM1، واستدعاء `halt()` أو `loop { hlt }`.
2. **القصور الشديد على الأجهزة الحقيقية:**
   - 99% من الحواسيب الحديثة لا تحتوي على منفذ تسلسلي عتادي موصول بكيبل COM.
   - في حال كان كارت الشاشة لم يدخل طور GOP بعد، أو حدث الخطأ بعد مسح الشاشة، يرى المستخدم مجرد **شاشة سوداء متجمدة** دون أدنى فكرة عما حدث!
   - لا يتم حفظ أي أثر للخطأ بعد إطفاء الجهاز.
3. **المواصفات الهندسية المقترحة:**
   - **بافر السجل الدائري الأولي في الذاكرة (`BOOT_LOG_BUFFER`):**
     تخصيص مصفوفة ثابتة بحجم 8KB تسجل كافة الأحداث مع طوابع زمنية عبر TSC.
   - **مسجل الأعطال الدائم على قرص ESP (`\EFI\qet4\boot.log`):**
     في حال حدوث أي خطأ قاتل وقبل تنفيذ `halt()`:
     يقوم البوتلودر بفتح ملف `boot.log` في قسم ESP (باستخدام `EFI_FILE_MODE_WRITE | EFI_FILE_MODE_CREATE`) وكتابة كافة رسائل التشخيص وسجلات المعالج وحالة الذاكرة، ثم إغلاقه لضمان حفظه الدائم على القرص!
   - **تسليم بافر السجل إلى `BootInfo`:**
     عند نجاح الإقلاع، يتم تمرير مؤشر بافر السجل `boot_info.early_log_addr` وحجمه للنواة لتدمجه مباشرة في سجل أحداث النواة الدائري `KLOG` (المطلب #43)، مما يتيح لأدوات مستخدم Ring 3 قراءة كامل قصة إقلاع الجهاز من أول ميكروثانية!

### دليل التصميم البرمجي (Code Blueprint)
```rust
// bootloader/src/main.rs
static mut BOOT_LOG_BUFFER: [u8; 8192] = [0; 8192];
static mut BOOT_LOG_LEN: usize = 0;

pub fn early_log(msg: &str) {
    unsafe {
        let cur = BOOT_LOG_LEN;
        let bytes = msg.as_bytes();
        let avail = 8192 - cur;
        let copy_sz = bytes.len().min(avail);
        if copy_sz > 0 {
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), BOOT_LOG_BUFFER.as_mut_ptr().add(cur), copy_sz);
            BOOT_LOG_LEN += copy_sz;
        }
    }
}

/// كتابة السجل في ملف boot.log على القرص وحفظه قبل التجمد في حالات الفشل القاتل
pub unsafe fn flush_panic_log_to_esp(root: *mut EfiFileProtocol, fatal_err: &str) {
    if root.is_null() { return; }

    early_log("\r\n[PANIC] FATAL BOOTLOADER FAILURE: ");
    early_log(fatal_err);
    early_log("\r\n");

    let log_filename: [u16; 9] = [
        b'b' as u16, b'o' as u16, b'o' as u16, b't' as u16,
        b'.' as u16, b'l' as u16, b'o' as u16, b'g' as u16,
        0u16,
    ];

    let mut log_handle: *mut EfiFileProtocol = core::ptr::null_mut();
    let status = ((*root).open)(
        root,
        &mut log_handle,
        log_filename.as_ptr(),
        0x0000000000000001 | 0x0000000000000002 | 0x8000000000000000, // READ | WRITE | CREATE
        0,
    );

    if status == EFI_SUCCESS && !log_handle.is_null() {
        let mut write_sz = BOOT_LOG_LEN as u64;
        let _ = ((*log_handle).write)(log_handle, &mut write_sz, BOOT_LOG_BUFFER.as_ptr() as *mut _);
        let _ = ((*log_handle).flush)(log_handle);
        let _ = ((*log_handle).close)(log_handle);
    }
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. إنشاء نظام التسجيل الأولي `early_log` في `bootloader/src/main.rs`.
2. إضافة دالة حفظ السجل على القرص `flush_panic_log_to_esp` واستدعائها في مسارات الخطأ القاتل.
3. إضافة حقلي `early_log_addr` و `early_log_len` في هيكل `BootInfo` في `abi/src/boot.rs`.
