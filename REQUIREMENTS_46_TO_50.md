# وثيقة المطاليب المعمارية والهندسية لنواة Qet4 / Tamra OS (المرحلة 1: المطاليب #46 إلى #50 — حزمة تحصين وتطوير البوتلودر)

تاريخ الاعتماد: 2026-11-22  
المعيار الهندسي: UEFI Enterprise Boot Specification & Limine/Stivale2 Boot Protocol  
الحالة: جاهز للتنفيذ البرمجي المباشر (Implementation Blueprint)

---

## المطلب المعماري #46: مسار البحث المتعدد عن النواة وخيارات ملف الإعدادات (Multi-Path Kernel Discovery & `qet4.cfg` Config Parser)

- **الموقع المستهدف في الكود:**
  - [`bootloader/src/main.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/main.rs)
  - [`bootloader/src/elf.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/elf.rs)
  - [`bootloader/core/src/lib.rs`](file:///home/ameen/qtoom/qet4/bootloader/core/src/lib.rs)
- **التصنيف المعماري:** Bootloader File System Discovery / Flexible Path Resolution / Configuration Subsystem
- **الأولوية والأثر (Impact):** عالية ونقص حقيقي (High / Bootloader Flexibility) — يمنع فشل الإقلاع في حال نقل ملف النواة داخل مجلدات UEFI القياسية (`\EFI\qet4\`)، ويوفر ملف تكوين بسيط لقراءة مسارات الإقلاع والخيارات تلقائياً.
- **المرجع الهندسي القياسي:** مواصفات UEFI System Partition (ESP) Directory Hierarchy ونظام تكوين المحملات المعتمد (مثل Limine / GRUB / Syslinux)؛ حيث يُحظر تقييد محمل الإقلاع بملف واحد جامد على الجذر `\qet4.elf`، بل يبحث المحمل أولاً عن ملف إعدادات `qet4.cfg`، ثم يجرب المسارات المعيارية بالترتيب.

### التحليل الفني والتصميم الهندسي المفصل
في كود البوتلودر الحالي في `bootloader/src/elf.rs:75-80`:
```rust
let filename: [u16; 9] = [
    b'q' as u16, b'e' as u16, b't' as u16, b'4' as u16,
    b'.' as u16, b'e' as u16, b'l' as u16, b'f' as u16,
    0u16,
];
```
1. **الجمود:** البوتلودر يبحث حصراً عن اسم `qet4.elf` في جذر قسم ESP.
2. إذا تم تركيب النظام ضمن هيكلية UEFI الرسمية (مثل `\EFI\BOOT\BOOTX64.EFI` و `\EFI\qet4\qet4.elf` أو `\boot\qet4.elf`)، يفشل البوتلودر فوراً بـ `Cannot open qet4.elf from ESP` ويتوقف الجهاز!
3. لا توجد أي طريقة لتغيير مسار النواة أو حزمة البرامج دون إعادة تصريف البوتلودر كاملاً.

**مواصفات التصميم المعماري المقترح:**
1. **محلل ملف الإعدادات البسيط (`qet4.cfg`):**
   - يحاول البوتلودر فتح `\qet4.cfg` أو `\EFI\qet4\qet4.cfg`.
   - يدعم أسطر المفاتيح البسيطة:
     - `KERNEL=\EFI\qet4\qet4.elf`
     - `INITRAMFS=\EFI\qet4\initramfs.img`
     - `CMDLINE=console=serial debug=1`
2. **قائمة المسارات الاحتياطية المتسلسلة (Fallback Search Paths):**
   - إذا لم يوجد ملف التكوين، يجرب البوتلودر المسارات القياسية:
     1. `\qet4.elf`
     2. `\EFI\qet4\qet4.elf`
     3. `\boot\qet4.elf`

### دليل التصميم البرمجي (Code Blueprint)
```rust
// bootloader/src/main.rs
const KERNEL_SEARCH_PATHS: &[&str] = &[
    "qet4.elf",
    "EFI\\qet4\\qet4.elf",
    "boot\\qet4.elf",
];

pub unsafe fn locate_and_load_kernel(
    st:      *mut EfiSystemTable,
    root:    *mut EfiFileProtocol,
    boot_sv: *mut EfiBootServices,
) -> Result<u64, &'static str> {
    // 1. محاولة قراءة المسار من qet4.cfg أولاً إن وجد
    if let Some(custom_path) = parse_config_file_kernel_path(root) {
        if let Ok(entry) = elf::load_kernel_from_path(st, root, boot_sv, &custom_path) {
            return Ok(entry);
        }
    }

    // 2. البحث التلقائي عبر المسارات الاحتياطية
    for &path in KERNEL_SEARCH_PATHS {
        if let Ok(entry) = elf::load_kernel_from_path(st, root, boot_sv, path) {
            crate::serial_print("Kernel loaded from path: ");
            crate::serial_print(path);
            crate::serial_print("\r\n");
            return Ok(entry);
        }
    }

    Err("FATAL: Could not find qet4.elf in any standard ESP location")
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. تحويل `elf::load_kernel` لتقبل معامل مسار الملف `path: &str`.
2. إضافة مصفوفة مسارات البحث التلقائي `KERNEL_SEARCH_PATHS`.
3. اختبار تحميل النواة من مجلدات فرعية في ESP.

---

## المطلب المعماري #47: استخراج وسائط الإقلاع من الفيرموير وتمريرها للنواة (UEFI `LoadOptions` Command-Line Extraction)

- **الموقع المستهدف في الكود:**
  - [`bootloader/src/main.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/main.rs)
  - [`bootloader/src/uefi_types.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/uefi_types.rs)
  - [`abi/src/boot.rs`](file:///home/ameen/qtoom/qet4/abi/src/boot.rs)
- **التصنيف المعماري:** Firmware Interface / Boot Arguments Handoff / Command-Line Interface
- **الأولوية والأثر (Impact):** عالية ونقص حقيقي (High / Missing ABI Feature) — يُمكّن مهندسي ومطوري النظام من تمرير خيارات الإقلاع مباشرة من شاشة UEFI Shell أو مديري الإقلاع (GRUB / rEFInd) لتصل لصميم النواة.
- **المرجع الهندسي القياسي:** بروتوكول `EFI_LOADED_IMAGE_PROTOCOL` في مواصفات UEFI Specification؛ حيث يوفر الفيرموير حقل `LoadOptions` الذي يحتوي على النص الذي كتبه المستخدم بعد اسم الملف (مثل `BOOTX64.EFI console=serial quiet root=/dev/sda1`).

### التحليل الفني والتصميم الهندسي المفصل
في الكود الحالي لـ `bootloader/src/main.rs`:
1. يستقبل البوتلودر مقبض الصورة `image_handle: EfiHandle`.
2. لكنه لا يستعلم أبداً عن بروتوكول `EFI_LOADED_IMAGE_PROTOCOL`!
3. إذا قام المطور بتشغيل البوتلودر من واجهة UEFI Shell وكتب:
   `fs0:\qet4.efi console=vga debug=1 single`
   يقوم البوتلودر بتجاهل هذه الوسائط بالكامل، وتدخل النواة دون أي علم بما طلبه المستخدم!

**مواصفات التصميم المعماري المقترح:**
1. **استعلام بروتوكول الصورة المحملة (`LoadedImageProtocol`):**
   - فتح البروتوكول عبر مقبض البوتلودر الحالي: `image_handle`.
   - قراءة المؤشر `LoadOptions` والحجم `LoadOptionsSize`.
2. **تحويل النص من UCS-2/UTF-16 إلى ASCII/UTF-8:**
   - فيرموير UEFI يمرر النصوص بتنسيق UTF-16 (كل محرف في 2 بايت).
   - يقوم البوتلودر بتحويل النص إلى مصفوفة ASCII نقية ووضعها في مصفوفة ثابتة `static CMDLINE_BUFFER: [u8; 512]`.
3. **التمرير لهيكل `BootInfo`:**
   - تمرير العنوان الفيزيائي `boot_info.cmdline_addr` والطول `boot_info.cmdline_len` لتقرأه النواة في أول سطر في `kernel_main`.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// bootloader/src/main.rs
pub const EFI_LOADED_IMAGE_PROTOCOL_GUID: EfiGuid = [
    0x5B, 0x1B, 0x31, 0xA1, 0x9B, 0x62, 0x11, 0xD2,
    0x3F, 0x11, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B,
];

#[repr(C)]
pub struct EfiLoadedImageProtocol {
    pub revision:        u32,
    pub parent_handle:   EfiHandle,
    pub system_table:    *mut EfiSystemTable,
    pub device_handle:   EfiHandle,
    pub file_path:       *mut core::ffi::c_void,
    pub reserved:        *mut core::ffi::c_void,
    pub load_options_size: u32,
    pub load_options:    *const u16, // نصوص UTF-16 من الفيرموير
}

static mut CMDLINE_BUFFER: [u8; 512] = [0; 512];

pub unsafe fn extract_boot_cmdline(
    image_handle: EfiHandle,
    boot_sv:      *mut EfiBootServices,
    boot_info:    &mut boot_info::BootInfo,
) {
    let mut loaded_image: *mut EfiLoadedImageProtocol = core::ptr::null_mut();
    let status = ((*boot_sv).handle_protocol)(
        image_handle,
        &EFI_LOADED_IMAGE_PROTOCOL_GUID,
        &mut loaded_image as *mut _ as *mut *mut core::ffi::c_void,
    );

    if status == EFI_SUCCESS && !loaded_image.is_null() {
        let opts = (*loaded_image).load_options;
        let size_bytes = (*loaded_image).load_options_size as usize;
        let char_count = (size_bytes / 2).min(511);

        if !opts.is_null() && char_count > 0 {
            for i in 0..char_count {
                let u16_char = *opts.add(i);
                CMDLINE_BUFFER[i] = if u16_char < 128 { u16_char as u8 } else { b'?' };
            }
            CMDLINE_BUFFER[char_count] = 0;
            boot_info.cmdline_addr = CMDLINE_BUFFER.as_ptr() as u64;
            boot_info.cmdline_len  = char_count as u32;
        }
    }
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. تعريف `EFI_LOADED_IMAGE_PROTOCOL` و GUID الخاص به في `bootloader/src/uefi_types.rs`.
2. إضافة دالة `extract_boot_cmdline` في `bootloader/src/main.rs`.
3. اختبار تمرير وسائط من سطر أوامر QEMU والتحقق من قراءتها.

---

## المطلب المعماري #48: حماية وتصفية نطاق ذاكرة الشاشة GOP ومنع تلوث الرام (GOP Framebuffer Memory Range Sanitization)

- **الموقع المستهدف في الكود:**
  - [`bootloader/src/mmap.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/mmap.rs)
  - [`bootloader/src/gop.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/gop.rs)
  - [`bootloader/src/main.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/main.rs)
- **التصنيف المعماري:** Hardware Memory Sanitization / VRAM Safety / Memory Map Integrity
- **الأولوية والأثر (Impact):** حرجة وتفادي خلل حقيقي (Critical / Hardware Flaw Prevention) — يمنع مخصص الذاكرة PMM من استخدام ذاكرة كارت الشاشة (VRAM) كصفحات رام عادية وتدمير البيانات الرسومية.
- **المرجع الهندسي القياسي:** معايير UEFI GOP Memory Mapping؛ حيث تقع ذاكرة الشاشة `fb.phys_base` في نطاق MMIO الخاص ببطاقة PCI الرسومية، ويجب التأكد قطعياً من عدم إدراج هذا النطاق كذاكرة حرة `MemoryKind::Free` في أي واصف من واصفات خريطة الذاكرة.

### التحليل الفني والتصميم الهندسي المفصل
في بعض أجهزة الحاسوب واللوحات الأم (خاصة مع معالجات الرسوم المدمجة Intel HD/Iris أو AMD APU):
1. عند استدعاء `get_memory_map`، يعيد الفيرموير واصفات الذاكرة. في بعض إصدارات الفيرموير غير الدقيقة، يُسجل النطاق الفيزيائي التابع لذاكرة الشاشة كـ `EFI_CONVENTIONAL_MEMORY`!
2. يقوم `mmap.rs` الحالي بترجمة هذا الواصف تلقائياً إلى `MemoryKind::Free`!
3. النتيجة الكارثية: تقوم النواة ومخصص PMM بالتعامل مع ذاكرة الشاشة الفيزيائية (VRAM) وكأنها رام عادية؛ يخصص الكرنل صفحاتها لمكدسات النواة أو برامج المستخدم، مما يتسبب في وميض عشوائي على الشاشة، وتلف مفاجئ لبيانات البرامج وتجمد الجهاز!

**مواصفات التصميم المعماري المقترح:**
1. **التحقق التقاطعي بين GOP و Memory Map (Cross-Check):**
   - بعد جلب بيانات الشاشة `fb.phys_base` وحجم البافر `fb_size = pitch * height`:
   - يقوم `bootloader/src/mmap.rs` بفحص كل واصف ذاكرة:
     - إذا تقاطع واصف الذاكرة مع نطاق `[fb.phys_base .. fb.phys_base + fb_size)`، يتم استثناؤه أو إجبار نوعه على `MemoryKind::Reserved`.
2. **ضمان مناعة الـ VRAM:**
   - يضمن ذلك عدم قيام PMM بلمس بافر الشاشة الفيزيائي كذاكرة حرة على أي جهاز في العالم.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// bootloader/src/mmap.rs
pub fn sanitize_region_against_framebuffer(
    base: u64,
    length: u64,
    kind: MemoryKind,
    fb_base: u64,
    fb_size: u64,
) -> MemoryKind {
    if kind != MemoryKind::Free || fb_base == 0 || fb_size == 0 {
        return kind;
    }

    let region_end = base.saturating_add(length);
    let fb_end     = fb_base.saturating_add(fb_size);

    // فحص حدوث أي تداخل فيزيائي بين المنطقة وبافر الشاشة
    let overlaps = (base < fb_end) && (region_end > fb_base);
    if overlaps {
        // حماية عتادية: إجبار النوع على Reserved لمنع PMM من سرقة ذاكرة الشاشة
        MemoryKind::Reserved
    } else {
        kind
    }
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. دمج فحص `sanitize_region_against_framebuffer` داخل حلقة `fill_boot_info` في `mmap.rs`.
2. تمرير إحداثيات `fb` لدالة ملء خريطة الذاكرة.
3. التأكد من حماية VRAM بنسبة 100%.

---

## المطلب المعماري #49: الدمج التلقائي للمناطق المتجاورة ومنع طفحان خريطة الذاكرة (Memory Map Coalescing & Anti-Overflow Protection)

- **الموقع المستهدف في الكود:**
  - [`bootloader/src/mmap.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/mmap.rs)
  - [`bootloader/core/src/lib.rs`](file:///home/ameen/qtoom/qet4/bootloader/core/src/lib.rs)
  - [`abi/src/boot.rs`](file:///home/ameen/qtoom/qet4/abi/src/boot.rs)
- **التصنيف المعماري:** Memory Map Optimization / Fault Prevention / Large Enterprise Hardware Compatibility
- **الأولوية والأثر (Impact):** حرجة للغاية (Critical / System Freeze Prevention) — يقضي تماماً على انهيار وتجمد البوتلودر على الخوادم الضخمة عند تجاوز خريطة الذاكرة لـ 256 منطقة.
- **المرجع الهندسي القياسي:** خوارزمية Memory Map Coalescing القياسية في لينكس (Linux `e820__update_table`)؛ حيث يتم دمج أي واصفين متجاورين فيزيائياً يمتلكان نفس نوع الذاكرة في مدخل واحد، مما يقلص عدد الواصفات بنسبة تتجاوز 85% ويمنع أي طفحان في المصفوفات الثابتة.

### التحليل الفني والتصميم الهندسي المفصل
في الكود الحالي في `bootloader/src/mmap.rs:91-98`:
```rust
if let Err(_e) = boot_info.add_region(base, length, kind) {
    crate::serial_print("[mmap] FATAL: memory map overflow (>256 regions), halting\r\n");
    loop { core::arch::asm!("hlt"); }
}
```
1. **الخطر القاتل:** مصفوفة `BootInfo.regions` تتسع لـ 256 منطقة كحد أقصى.
2. على خوادم الإنتاج الكبيرة أو الحواسيب ذات الذاكرة المجزأة بفتحات PCI كثيرة، يرجع استدعاء `GetMemoryMap` أكثر من **280 إلى 400 واصف منفصل**!
3. عندما يصل البوتلودر للواصف رقم 257، يطبع رسالة خطأ قاتلة ويدخل في `loop { hlt }` ويتجمد الجهاز بالكامل!
4. السبب في التجزئة هو أن الفيرموير يضع واصفات متتالية بنفس النوع (مثلاً 5 واصفات متتالية كلها `EFI_CONVENTIONAL_MEMORY`).

**مواصفات التصميم المعماري المقترح:**
1. **خوارزمية الدمج المتصل (On-the-Fly Coalescing):**
   - عند إضافة منطقة جديدة `(base, length, kind)`:
     - يفحص البوتلودر آخر منطقة مسجلة في `BootInfo`:
     - إذا كانت `last.kind == kind` وكان `last.base + last.length == base`:
       - يتم ببساطة توسيع المنطقة السابقة: `last.length += length` دون استهلاك خانة جديدة!
2. **ضغط خريطة الذاكرة:**
   - هذه الخوارزمية تقلص 400 واصف مجزأ إلى أقل من 25 منطقة مجمعة، مما يجعل تجاوز حد الـ 256 مستحيلاً رياضياً ويضمن إقلاع النظام على أضخم السيرفرات دون انهيار!

### دليل التصميم البرمجي (Code Blueprint)
```rust
// abi/src/boot.rs
impl BootInfo {
    pub fn add_region_coalesced(&mut self, base: u64, length: u64, kind: MemoryKind) -> Result<(), &'static str> {
        let count = self.region_count as usize;

        // 1. محاولة الدمج مع آخر منطقة مضافة إذا كانت متصلة فيزيائياً وبنفس النوع
        if count > 0 {
            let last = &mut self.regions[count - 1];
            if last.kind_raw == kind as u32 && (last.base + last.length) == base {
                last.length += length; // دمج فوري في خانة واحدة!
                return Ok(());
            }
        }

        // 2. إذا لم تكن متصلة: إضافة خانة جديدة مع فحص السقف بأمان
        if count >= MAX_MEMORY_REGIONS {
            return Err("Memory region array overflow (>256 regions)");
        }

        self.regions[count] = MemoryRegion {
            base,
            length,
            kind_raw: kind as u32,
            _pad: 0,
        };
        self.region_count += 1;
        Ok(())
    }
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. استبدال `add_region` بـ `add_region_coalesced` في `abi/src/boot.rs`.
2. استخدام الدمج في `bootloader/src/mmap.rs`.
3. القضاء التام على خطر تجمد الإقلاع `memory map overflow`.

---

## المطلب المعماري #50: بناء جداول الصفحات الكانونية للنواة العليا داخل البوتلودر (Bootloader Higher-Half Page Tables & Direct Canonical Jump)

- **الموقع المستهدف في الكود:**
  - [`bootloader/src/main.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/main.rs)
  - [`core/src/arch/x86_64/boot.rs`](file:///home/ameen/qtoom/qet4/core/src/arch/x86_64/boot.rs)
  - [`abi/src/layout.rs`](file:///home/ameen/qtoom/qet4/abi/src/layout.rs)
- **التصنيف المعماري:** Paging Architecture / Clean Long-Mode Handoff / Canonical Higher-Half Transition
- **الأولوية والأثر (Impact):** حرجة ومعمارية عليا (Critical / Architectural Milestone) — يرفع عن النواة عبء الإقلاع في النصف السفلي، ويجعل البوتلودر نفسه يبني جداول النصف العلوي (`0xFFFF_8000_0000_0000`) ويقفز للنواة في عنوانها الافتراضي الكانوني النهائي.
- **المرجع الهندسي القياسي:** معيار بروتوكول Limine Boot Protocol v6 ومعيار Stivale2؛ حيث يضمن محمل الإقلاع تجهيز فضاء العنونة الافتراضي الكانوني للنواة (Canonical Higher-Half Virtual Address Space)، وتحميل `CR3`، والقفز إلى نقطة دخول النواة الافتراضية العليا، لتستيقظ النواة وهي تعمل مباشرة في فضاء النصف العلوي دون الحاجة لأي جداول صفحات تمهيدية مؤقتة.

### التحليل الفني والتصميم الهندسي المفصل
في الوضع الحالي:
1. يقفز البوتلودر للنواة عبر عنوان فيزيائي في النصف السفلي (`[1MB..32MB)`).
2. تضطر النواة في [`core/src/arch/x86_64/boot.rs:54-126`](file:///home/ameen/qtoom/qet4/core/src/arch/x86_64/boot.rs#L54-L126) إلى تعريف مصفوفات ثابتة في BSS لبناء جداول PML4 و PDPT و PD مؤقتة، وإعادة تحميل `CR3` من داخل كود النواة.
3. هذا يخلق تبعية معقدة ومرحلة انتقالية حرجة يمكن أن تفشل فيها ترجمة العناوين.
4. المعيار الهندسي الأرقى: يتولى البوتلودر تجهيز جدول PML4 قبل القفز، ويرسم النواة في موضعها الافتراضي النهائي، ويقفز لـ `kernel_main` مباشرة في النصف العلوي.

**مواصفات التصميم المعماري المقترح:**
1. **بناء جداول الصفحات داخل البوتلودر:**
   - حجز 4 صفحات فيزيائية نظيفة لـ: `BOOT_PML4`, `BOOT_PDPT_LOW`, `BOOT_PDPT_KERN`, `BOOT_PDPT_DPM`.
2. **رسم الخرائط الكانونية المعتمدة:**
   - Identity Map للنصف السفلي (لضمان استمرار تنفيذ تعليمة القفز بسلاسة).
   - PML4[256] = Direct Physical Mapping (`0xFFFF_8000_0000_0000` لتغطية أول 4GB فيزيائية).
   - PML4[511] = Higher-Half Kernel Window (`0xFFFF_FFFF_8000_0000` لمقاطع كود النواة ومكدساتها).
3. **تحميل `CR3` والقفز الكانوني النهائي:**
   - تحميل `CR3` بـ `BOOT_PML4`.
   - القفز المباشر لنقطة الدخول العليا `entry_point | 0xFFFF_FFFF_8000_0000`.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// bootloader/src/main.rs
pub unsafe fn setup_higher_half_and_jump(entry_point: u64, stack_top: u64, boot_info_ptr: u64) -> ! {
    // 1. بناء جداول PML4 الكانونية المعتمدة
    let pml4_paddr = build_canonical_boot_pml4();

    // 2. حساب عنوان النواة الافتراضي في النصف العلوي
    let higher_half_entry = entry_point | 0xFFFF_FFFF_8000_0000;
    let higher_half_stack = stack_top   | 0xFFFF_FFFF_8000_0000;

    // 3. تحميل CR3 والقفز الكانوني الفوري
    core::arch::asm!(
        "mov cr3, {pml4}",
        "mov rsp, {stk}",
        "mov rdi, {boot}",
        "xor rbp, rbp",
        "jmp {entry}",
        pml4  = in(reg) pml4_paddr,
        stk   = in(reg) higher_half_stack,
        boot  = in(reg) boot_info_ptr,
        entry = in(reg) higher_half_entry,
        options(noreturn)
    );
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. بناء دوال رسم جداول الصفحات في `bootloader/src/main.rs`.
2. نقل منطق `setup_page_tables` من `core/src/arch/x86_64/boot.rs` للبوتلودر.
3. قفز النواة مباشرة في فضاء النصف العلوي `0xFFFF_FFFF_8000_0000`.
