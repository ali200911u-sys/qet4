---
id: "bootloader"
order: 1
num: "01"
crate: "bootloader"
icon: "🚀"
title: "محمل الإقلاع النقي من الصفر بـ Rust والتحقق الرياضي الكامل"
subtitle: "Pure Rust UEFI Bootloader"
desc: "إقلاع UEFI نقي بالكامل، جلب خريطة الذاكرة EFI، تهيئة GOP Framebuffer، وتحميل نواة ELF مع 39 برهاناً رياضياً."
lead: "بناء محمل إقلاع UEFI كامل من الصفر المطلق بلغة Rust نقية (Bare Metal)، بدون أي Crate خارجي نهائياً، مع استدعاء بروتوكولات الفيرموير عبر FFI الصافي، وحل معضلة تغير خريطة الذاكرة في ExitBootServices، ومحصن بـ 39 إثباتاً رياضياً رسمياً بأداة Kani."
target: "bootloader.html"
tags:
  - "39 إثبات رسمي بـ Kani"
  - "14 اختبار وحدة على الـ Host"
  - "خريطة ذاكرة UEFI 2.10"
  - "GOP Framebuffer 32-bit"
  - "0 Crates (اعتماد مطلق)"
specs:
  - icon: "⚙️"
    label: "الهدف العتادي"
    value: "x86_64-unknown-uefi"
  - icon: "📦"
    label: "الحزم الخارجية"
    value: "0 Crates (اعتماد مطلق على الذات)"
  - icon: "📏"
    label: "المواصفة المعتمدة"
    value: "UEFI Spec 2.10"
  - icon: "🛡️"
    label: "التحقق الرياضي"
    value: "39 إثبات رسمي بـ Kani (نجاح 100%)"
  - icon: "🎯"
    label: "نقطة الدخول"
    value: "efi_main (calling convention: efiapi)"
---

## 1. الفلسفة المعمارية: التحرر المطلق من أي مكتبة خارجية

                

في هندسة أنظمة التشغيل الحديثة المكتوبة بلغة Rust، يعتمد الغالبية الساحقة من المطورين على حزم جاهزة مثل `uefi-rs` أو حزم بوتلودر معلبة. في مشروع كيت4، اتخذنا قراراً معمارياً حاسماً: **حظر الحزم الخارجية بالكامل داخل البوتلودر**.

                
:::important
**المبدأ الهندسي:** محمل الإقلاع هو خط الدفاع الأول للنظام والكيان الوحيد الذي يحتك مباشرة بفيرموير اللوحة الأم (Firmware). الاعتماد على حزم خارجية يعني إدخال آلاف أسطر الأكواد غير الموثوقة إلى أكثر نقطة حساسة في عمر الجهاز.
:::

                

تمت كتابة مواصفة **UEFI Specification 2.10** سطراً بسطر عبر مؤشرات Rust الخام (Raw Pointers) والـ FFI الصافي. كل استدعاء للفيرموير يتم عبر اتفاقية الاستدعاء القياسية `extern "efiapi"`، والتي تُترجم على معمارية x86_64 إلى **Microsoft x64 Calling Convention** (تمرير المعاملات في `rcx, rdx, r8, r9` مع حجز مساحة ظل 32-byte Shadow Space إلزامية في المكدس).

                
```rust:rust (bootloader/src/uefi_types.rs)
// تعريف واجهات UEFI FFI الصافية بدون أي crate خارجي
pub type EfiStatus  = u64;
pub type EfiHandle  = *mut core::ffi::c_void;
pub const EFI_SUCCESS: EfiStatus = 0;

#[repr(C)]
pub struct EfiSystemTable {
    pub hdr:                  EfiTableHeader,
    pub firmware_vendor:      *const u16,
    pub firmware_revision:    u32,
    pub console_in_handle:    EfiHandle,
    pub con_in:               *mut core::ffi::c_void,
    pub console_out_handle:   EfiHandle,
    pub con_out:              *mut EfiSimpleTextOutputProtocol,
    pub standard_error_handle:EfiHandle,
    pub std_err:              *mut core::ffi::c_void,
    pub runtime_services:     *mut core::ffi::c_void,
    pub boot_services:        *mut EfiBootServices,
    pub number_of_table_entries: usize,
    pub configuration_table:  *const EfiConfigurationTable,
}
```

                

## 2. الهيكلية المعمارية: تشريح الوحدات الست

                

| الوحدة البرمجية | الملف المصدري | المسؤولية المعمارية |
| --- | --- | --- |
| **المايسترو ونقطة الدخول** | `bootloader/src/main.rs` | إدارة نقطة الدخول `efi_main`، قيادة تسلسل الإقلاع، وحسم القفزة النهائية للنواة بـ Inline Assembly. |
| **واجهات الفيرموير الخام** | `bootloader/src/uefi_types.rs` | تمثيل بروتوكولات UEFI 2.10، المعرفات الفريدة (GUIDs)، وجداول الخدمات بالـ Raw Pointers. |
| **محمل ومحلل ELF64** | `bootloader/src/elf.rs` | فتح الـ ESP، قراءة مقاطع `PT_LOAD`، حجز الذاكرة الفيزيائية وتصفير فضاء الـ BSS. |
| **سائق الشاشة الرسومية** | `bootloader/src/gop.rs` | التعامل مع بروتوكول GOP، استخراج Linear Framebuffer الفيزيائي بدقة 32-bit. |
| **مترجم خريطة الذاكرة** | `bootloader/src/mmap.rs` | استخراج `EFI_MEMORY_DESCRIPTOR` وتصنيف الذاكرة (Free, Reserved, ACPI) وتعبئة BootInfo. |
| **عقد التسليم الموحد** | `bootloader/src/boot_info.rs` | بنية `BootInfo` المعيارية التي تسلم للنواة في مسجل `rdi` بتطابق `repr(C)` تام. |

                <!-- توثيق دوال البوتلودر بالتفصيل -->
                

## 3. المرجع البرمجي لدوال ووظائف البوتلودر (Bootloader API Functions)

                

يوضح الجدول التالي كافة الدوال والعمليات المحورية المنفذة داخل محمل الإقلاع، مع تواقيعها البرمجية وشروط السلامة العتادية:

                

| الدالة والتوقيع (Function Signature) | الوحدة / الملف | الوظيفة والمسؤولية | شروط الأمان ومحاذاة العتاد |
| --- | --- | --- | --- |
| `pub extern "efiapi" fn efi_main(image_handle: EfiHandle, system_table: *mut EfiSystemTable) -&gt; EfiStatus` | `main.rs` | نقطة الدخول المعيارية التي يستدعيها الفيرموير عند الإقلاع. | تلتزم باتفاقية `efiapi`، وتفترض صحة مؤشر جدول النظام. |
| `unsafe fn boot_main(image_handle: EfiHandle, st: *mut EfiSystemTable) -&gt; EfiStatus` | `main.rs` | إدارة التسلسل الحتمي: تهيئة COM1 → GOP → ACPI → ELF → Mmap → ExitBootServices. | تنفذ عمليات غير آمنة للتعامل مع مؤشرات الفيرموير والذاكرة المجردة. |
| `pub unsafe fn serial_init()` | `main.rs` | تهيئة شريحة UART 16550 عند المنفذ `0x3F8` بمعدل 115200 baud. | تكتب مباشرة على منافذ I/O (Port 0x3F8 - 0x3FD) دون الاعتماد على مقاطعات. |
| `pub unsafe fn serial_print(s: &amp;str)` | `main.rs` | إرسال السلاسل النصية بايت تلو الآخر للمنفذ التسلسلي مع انتظار جاهزية المسجل `LSR`. | تتحقق من حالة `inb(0x3FD) &amp; 0x20` قبل كتابة كل حرف لتفادي فقدان البيانات. |
| `pub unsafe fn locate_framebuffer(bs: *mut EfiBootServices) -&gt; Option&lt;FramebufferInfo&gt;` | `gop.rs` | البحث عن بروتوكول `GraphicsOutputProtocol` واستخراج عنوان الـ Framebuffer الفيزيائي وأبعاده. | تستخرج `FrameBufferBase` و `HorizontalResolution` وتفحص صحة العنوان الفيزيائي. |
| `pub unsafe fn find_rsdp(st: *mut EfiSystemTable) -&gt; u64` | `main.rs` | مسح `ConfigurationTable` للبحث عن GUID جدول ACPI 2.0 RSDP أو ACPI 1.0. | مقارنة ثنائية مع `ACPI_20_TABLE_GUID` لاستخراج عنوان جدول المعالجات المتعددة (SMP). |
| `pub unsafe fn load_kernel(st: *mut EfiSystemTable, root: *mut EfiFileProtocol, bs: *mut EfiBootServices) -&gt; Result&lt;u64, &amp;'static str&gt;` | `elf.rs` | قراءة ملف `qet4.elf`، التحقق من الترويسة، حجز مقاطع `PT_LOAD` عند 1MB، وتصفير الـ BSS. | حجز الذاكرة بنمط `AllocateAddress` لمنع التضارب، وإرجاع عنوان نقطة الدخول `e_entry`. |
| `pub unsafe fn fill_boot_info(mmap_raw: *const u8, size: usize, desc_size: usize, info: &amp;mut BootInfo)` | `mmap.rs` | تحويل واصفات ذاكرة UEFI المعقدة إلى مصفوفة مناطق ذاكرة `MemoryRegion` نقية ومبسطة. | تصنيف النطاقات (Free / Reserved / ACPI) وتوحيد المناطق المتجاورة بحد أقصى 256 منطقة. |
| `unsafe fn jump_to_kernel(entry_point: u64, stack_top: u64, boot_info: u64) -&gt; !` | `main.rs` | القفزة العارية (Naked Jump): تعطيل المقاطعات، تفعيل مكدس 64KB النظيف، وتمرير `BootInfo` في `rdi`. | تفرض محاذاة `and rsp, -16` وتصفر `rbp` لمنع تسريب أي سياق قديم من الفيرموير. |

                

## 4. دراما "لحظة اللاعودة" (ExitBootServices) ومعضلة MapKey

                

تعتبر لحظة استدعاء `exit_boot_services` هي اللحظة الأخطر في حياة النظام؛ فبمجرد نجاحها، **تموت خدمات UEFI بالكامل**: لا توجد دوال طباعة، ولا مخصص ذاكرة، ولا مقاطعات فيرموير.

                
:::warning
**الفخ القاتل (MapKey Invalidation):** يشترط معيار UEFI أن يتطابق مفتاح خريطة الذاكرة `MapKey` مع آخر حالة للذاكرة. إذا قام الفيرموير بأي تخصيص داخلي طفيف بين لحظة جلب الخريطة ولحظة الخروج، سيفشل الاستدعاء ويرمي خطأ `EFI_INVALID_PARAMETER`، مما يؤدي لانهيار البوتلودرات غير المحترفة!
:::

                

حللنا هذه المعضلة عبر **حلقة استرداد دفاعية متزامنة (Retry Mechanism)**: إذا فشل الاستدعاء الأول، يعيد البوتلودر استدعاء `get_memory_map` لتحديث `MapKey` الجديد فوراً، ثم يعيد استدعاء `exit_boot_services` ثانية.

                
```rust:rust (آلية الاسترداد في bootloader/src/main.rs)
let exit_status = ((*boot_sv).exit_boot_services)(image_handle, map_key);
if exit_status != EFI_SUCCESS {
    // خريطة الذاكرة تغيرت أثناء العمليات السابقة — تحديث فوري للمفتاح
    let mut mmap_size2 = MMAP_BUFFER_SIZE as u64;
    let mut map_key2   = 0u64;
    let mut desc_size2 = descriptor_size;
    let mut desc_ver2  = descriptor_ver;

    ((*boot_sv).get_memory_map)(
        &mut mmap_size2,
        mmap_ptr as *mut EfiMemoryDescriptor,
        &mut map_key2,
        &mut desc_size2,
        &mut desc_ver2,
    );

    // إعادة المحاولة بالمفتاح الطازج
    let exit_status2 = ((*boot_sv).exit_boot_services)(image_handle, map_key2);
    if exit_status2 != EFI_SUCCESS {
        loop { core::arch::asm!("hlt"); }
    }
}

// ⚠️ نقطة اللاعودة — إخماد المقاطعات القديمة فوراً
core::arch::asm!("cli", options(nostack, preserves_flags));
```

                

## 5. القفزة الأسطورية إلى قلب النواة (The Naked Jump)

                
```rust:rust (Inline Assembly للقفز للكرنل)
let stack_top = (KERNEL_STACK.get() as *mut u8).add(64 * 1024) as u64;
let boot_ptr  = boot_info as u64;

// قفزة الاسمبلي المباشرة لتسليم الراية للنواة
core::arch::asm!(
    "cli",              // 1. تأكيد تعطيل المقاطعات العتادية
    "mov rsp, {stk}",   // 2. تفعيل مكدس النواة النظيف المستقل
    "and rsp, -16",     // 3. فرض محاذاة 16-byte الصارمة (معيار System V ABI)
    "mov rdi, {boot}",  // 4. تمرير مؤشر BootInfo كأول معامل في مسجل rdi
    "xor rbp, rbp",     // 5. تصفير الـ Frame Pointer لإنهاء مسار التتبع القديم
    "jmp {entry}",      // 6. القفز الصريح لنقطة دخول النواة kernel_main_uefi!
    entry = in(reg) entry_point,
    stk   = in(reg) stack_top,
    boot  = in(reg) boot_ptr,
    options(noreturn)
);
```

                

## 6. التحقق الرياضي الرسمي بـ Kani (39 إثباتاً رسمياً)

                

| مجال الإثبات الرياضي | عدد الإثباتات | الخاصية الرياضية المثبتة |
| --- | --- | --- |
| **لا-متغيرات عدم تداخل الذاكرة** | 8 إثباتات | إثبات قاطع بأن مساحات الكرنل والمكدس والـ BootInfo ومخزن الخريطة يستحيل أن تتداخل: `KernelRange ∩ StackRange = ∅`. |
| **محاذاة المكدس والصفحات** | 6 إثباتات | إثبات أن قمة المكدس تحقق دائماً `stack_top mod 16 = 0` لمنع استثناءات `#GP`، ومحاذاة الصفحات لـ `4096`. |
| **تحصين محلل ELF64** | 10 إثباتات | استحالة حدوث Buffer Overflow أو Integer Overflow حتى عند تمرير ملف ELF خبيث أو تالف الحقول. |
| **حتمية آلة الحالات (FSM)** | 8 إثباتات | إثبات أن مسار الانتقال من الحالة الابتدائية `S₀` إلى النهائية `Sfinal` حتمي، ويستحيل القفز للنواة في حال فشل أي متطلب إلزامي. |
| **سلامة عقود الوظائف (Contracts)** | 7 إثباتات | التحقق الصارم من شروط Preconditions و Postconditions لكافة دوال تحويل الذاكرة. |
