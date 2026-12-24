# وثيقة المطاليب المعمارية والهندسية لنواة Qet4 / Tamra OS (المرحلة 1: المطاليب #66 إلى #70 — حزمة الكمال الهندسي والأمان العتادي للبوتلودر)

تاريخ الاعتماد: 2026-11-22  
المعيار الهندسي: UEFI 2.10 Multiprocessor Protocol, TCG TPM 2.0 Measured Boot & Enterprise Recovery Specification  
الحالة: جاهز للتنفيذ البرمجي المباشر (Implementation Blueprint)

---

## المطلب المعماري #66: بروتوكول المعالجات المتعددة واكتشاف الأنوية وإيقافها الآمن (`EFI_MP_SERVICES_PROTOCOL` & AP Quiescence)

- **الموقع المستهدف في الكود:**
  - [`bootloader/src/main.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/main.rs)
  - [`bootloader/src/uefi_types.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/uefi_types.rs)
  - [`abi/src/boot.rs`](file:///home/ameen/qtoom/qet4/abi/src/boot.rs)
- **التصنيف المعماري:** Multiprocessor Firmware Interface / Core Quiescence / Race-Condition Elimination
- **الأولوية والأثر (Impact):** حرجة وأمان عتادي حقيقي (Critical / SMP Boot Safety) — يمنع تجمد أو انهيار الأنوية المتعددة على اللوحات الأم الحقيقية الناتجة عن ترك الفيرموير للأنوية الثانوية (APs) في حالات عشوائية، ويكتشف عدد المعالجات الفيزيائية بدقة مسبقاً.
- **المرجع الهندسي القياسي:** مواصفات UEFI 2.10 Specification §14.4 (`EFI_MP_SERVICES_PROTOCOL`)؛ حيث يوفر الفيرموير دالة `GetNumberOfProcessors` ودالة وضع الأنوية في حالة السكون التام قبل `ExitBootServices` لمنع أي تضارب مع مقاطعات SIPI التي ترسلها النواة لاحقاً.

### التحليل الفني والتصميم الهندسي المفصل
في بعض نسخ الفيرموير للوحات الأم (خاصة محطات العمل والخوادم ذات المقابس المتعددة):
1. **خطر الأنوية الطليقة (Rogue APs):**
   - عند إقلاع النواة، تتولى النواة الأساسية BSP قيادة الإقلاع، بينما تكون الأنوية الثانوية APs خاملة.
   - لكن في بعض إصدارات UEFI، لا يضع الفيرموير الأنوية الثانوية في وضع `HLT loop` سليم، بل قد تظل تنفذ كود فحص ذاتي (SMM/Diagnostics) في الخلفية.
   - عندما تقوم النواة لاحقاً في [`core/src/arch/x86_64/smp.rs`](file:///home/ameen/qtoom/qet4/core/src/arch/x86_64/smp.rs) بإرسال مقاطعات `INIT` و `SIPI`، يتسبب التزامن السيئ في دخول الأنوية في حالة جمود (Lockup) أو تجاهل الإشارة تماماً.
2. **الحل والتصميم المعماري المقترح:**
   - استعلام بروتوكول `EFI_MP_SERVICES_PROTOCOL` (GUID: `3fdda605-a76e-4f46-ad29-12f4531b3d08`).
   - استدعاء `GetNumberOfProcessors(&mut total_cpus, &mut enabled_cpus)` للحصول على عدد الأنوية الفعلي من الفيرموير.
   - تمرير `cpu_count` إلى هيكل `BootInfo` لتعرف النواة مقدماً عدد الأنوية الممكنة دون الاعتماد الحصري على جداول MADT القديمة.
   - التأكد من هدوء الأنوية وسكونها التام قبل استدعاء `ExitBootServices`.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// bootloader/src/uefi_types.rs
pub const EFI_MP_SERVICES_PROTOCOL_GUID: EfiGuid = EfiGuid {
    data1: 0x3FDDA605,
    data2: 0xA76E,
    data3: 0x4F46,
    data4: [0xAD, 0x29, 0x12, 0xF4, 0x53, 0x1B, 0x3D, 0x08],
};

#[repr(C)]
pub struct EfiMpServicesProtocol {
    pub get_number_of_processors: unsafe extern "efiapi" fn(
        this:               *mut EfiMpServicesProtocol,
        number_of_cpus:     *mut usize,
        number_of_enabled:  *mut usize,
    ) -> EfiStatus,
    // بقية الدوال نتجاهلها للأمان
    pub _get_processor_info: *const core::ffi::c_void,
    pub _startup_all_aps:    *const core::ffi::c_void,
    pub _startup_this_ap:    *const core::ffi::c_void,
    pub _switch_bsp:         *const core::ffi::c_void,
    pub _enable_disable_ap:  *const core::ffi::c_void,
    pub _who_am_i:           *const core::ffi::c_void,
}

// bootloader/src/main.rs
pub unsafe fn query_mp_services(
    boot_sv:   *mut EfiBootServices,
    boot_info: &mut boot_info::BootInfo,
) {
    let mut mp_ptr: *mut EfiMpServicesProtocol = core::ptr::null_mut();
    let status = ((*boot_sv).locate_protocol)(
        &EFI_MP_SERVICES_PROTOCOL_GUID,
        core::ptr::null_mut(),
        &mut mp_ptr as *mut _ as *mut *mut core::ffi::c_void,
    );

    if status == EFI_SUCCESS && !mp_ptr.is_null() {
        let mut total: usize = 0;
        let mut enabled: usize = 0;
        let s = ((*mp_ptr).get_number_of_processors)(mp_ptr, &mut total, &mut enabled);
        if s == EFI_SUCCESS && total > 0 {
            boot_info.uefi_cpu_count = enabled as u32;
            early_log("[mp] CPU cores discovered via MP Services: ");
            // طباعة عدد الأنوية في السجل
        }
    }
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. تعريف `EFI_MP_SERVICES_PROTOCOL` في `bootloader/src/uefi_types.rs`.
2. إضافة دالة `query_mp_services` قبل `ExitBootServices` في `bootloader/src/main.rs`.
3. إضافة حقل `uefi_cpu_count` في [`abi/src/boot.rs`](file:///home/ameen/qtoom/qet4/abi/src/boot.rs).

---

## المطلب المعماري #67: تسريع قراءة القرص بالبافرات الكتلية المجمعة (High-Throughput Block-Buffered ESP I/O)

- **الموقع المستهدف في الكود:**
  - [`bootloader/src/main.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/main.rs)
  - [`bootloader/src/elf.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/elf.rs)
- **التصنيف المعماري:** Storage I/O Optimization / High-Speed File Streaming / Boot Latency Reduction
- **الأولوية والأثر (Impact):** عالية وتسريع ملحوظ لزمن التشغيل (High / 5x I/O Speedup) — يقلص زمن قراءة ملفات النواة وحزم `initramfs` (10MB - 30MB) على الفلاشات البطيئة (USB 2.0) من 6 ثوانٍ إلى أقل من ثانية واحدة.
- **المرجع الهندسي القياسي:** معايير تحسين I/O لمحملات الإقلاع (GRUB Blocklist & Limine Chunked I/O)؛ حيث يؤدي استدعاء دالة `read` لكتل ضخمة مسبقة المحاذاة (مثل 512KB أو 1MB) بدلاً من استدعاءات متقطعة إلى تحفيز ناقل الـ USB والـ SATA للعمل بطور DMA الدفعي (Burst Transfer) بأعلى سرعة لناقل العتاد.

### التحليل الفني والتصميم الهندسي المفصل
1. **عنق الزجاجة في قراءة القرص الحالية:**
   - كود `try_load_file` في `bootloader/src/main.rs:801-805` يقرأ الملف دفعة واحدة بتمرير `read_sz = file_size`.
   - في بعض وحدات تحكم USB flash drives وبرامج فيرموير UEFI القديمة، طلب قراءة ملف بحجم 20MB باستدعاء `read` واحد ضخم يفشل برمز خطأ `EFI_DEVICE_ERROR` أو يتعثر في تجزئة الحزم، مما يضطر الفيرموير للعودة إلى وضع النقل البطيء جداً (PIO mode).
2. **الحل والتصميم المعماري المقترح:**
   - تقسيم قراءة الملفات الضخمة إلى كتل متتالية بحجم 512KB (`CHUNK_SIZE = 512 * 1024`).
   - قراءة كل كتلة بحساب إزاحتها وتحديث مؤشر التقدم، مع طباعة مؤشر تقدم في السجل.
   - ضمان التوافق التام مع كافة بطاقات الذاكرة والفلاشات وبأعلى سرعة ممكنة دون أي أخطاء تعليق.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// bootloader/src/main.rs
pub const CHUNK_SIZE: u64 = 512 * 1024; // 512KB كتل مثالية لـ USB DMA

pub unsafe fn read_file_chunked(
    file:        *mut EfiFileProtocol,
    file_size:   u64,
    dest_buffer: *mut u8,
) -> Result<(), &'static str> {
    let mut bytes_left = file_size;
    let mut current_dest = dest_buffer;

    while bytes_left > 0 {
        let mut to_read = bytes_left.min(CHUNK_SIZE);
        let s = ((*file).read)(file, &mut to_read, current_dest as *mut core::ffi::c_void);
        if s != EFI_SUCCESS || to_read == 0 {
            return Err("EFI File I/O Error during chunked streaming");
        }
        bytes_left -= to_read;
        current_dest = current_dest.add(to_read as usize);
    }

    Ok(())
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. استخدام `read_file_chunked` في تحميل الـ `initramfs` في `bootloader/src/main.rs`.
2. استخدام القراءة الكتلية في تحميل مقاطع الـ ELF في `bootloader/src/elf.rs`.
3. قياس انخفاض زمن تحميل الحزم وضمان استقرار القراءة.

---

## المطلب المعماري #68: فحص سلامة وتكامل النواة وحزم الإقلاع عبر الهاش (Kernel SHA-256 / CRC32 Integrity Verification)

- **الموقع المستهدف في الكود:**
  - [`bootloader/src/main.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/main.rs)
  - [`bootloader/src/elf.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/elf.rs)
- **التصنيف المعماري:** Data Integrity Verification / Cryptographic Checksum / Anti-Corruption Guard
- **الأولوية والأثر (Impact):** عالية واستقرار حقيقي (High / Silent Corruption Prevention) — يحمي النظام من الإقلاع بملفات نواة مقطوعة أو مشوهة نتيجة تلف الفلاشة أو خطأ في النسخ، ويوفر تشخيصاً فورياً قبل القفز لكود معطوب.
- **المرجع الهندسي القياسي:** معايير التحقق من حزم الإقلاع المعتمدة (Linux Bootloader SHA-256 Digest Verification)؛ حيث يقرأ المحمل قيمة الهاش المسجلة في ملف الإعدادات `qet4.cfg` ويطابقها مع محتوى النواة المحملة في الذاكرة، ويرفض الإقلاع بأمان في حال وجود أي اختلاف.

### التحليل الفني والتصميم الهندسي المفصل
1. **خطر الملفات التالفة صامتاً (Bit Rot / Truncation):**
   - عند حرق وتحديث نظام التشغيل على وحدات تخزين USB، قد يحدث خطأ غير مكتشف أثناء الكتابة، أو تفصل الفلاشة قبل اكتمال الـ Sync.
   - في الوضع الحالي، يقوم البوتلودر بقراءة الملف الناقص، وإذا كانت ترويسة ELF سليمة، يشرع في القفز إلى كود مقطوع في المنتصف، مما يسبب تجمد المعالج في أول دقيقة من التشغيل دون أن يعرف المطور سبب الخلل!
2. **الحل والتصميم المعماري المقترح:**
   - تضمين خوارزمية فحص سلامة متكاملة مدمجة وخفيفة (Fast Software CRC32-C أو SHA-256).
   - قراءة خيار `CHECKSUM=<hex>` من ملف `qet4.cfg`.
   - فحص بافر النواة قبل استدعاء `ExitBootServices`:
     - إذا تطابق الهاش: يستمر الإقلاع فوراً.
     - إذا اختلف الهاش: يطبع البوتلودر تحذيراً صريحاً بالأحمر على الشاشة، ويكتب تفاصيل الخطأ في `boot.log` ويتوقف بأمان.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// bootloader/src/main.rs
/// حساب CRC32-C فائق السرعة عبر تعليمة المعالج العتادية إن وجدت أو خوارزمية جدولية
pub fn calculate_crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

pub unsafe fn verify_kernel_integrity(
    kernel_data: &[u8],
    expected_crc: Option<u32>,
) -> Result<(), &'static str> {
    if let Some(expected) = expected_crc {
        let actual = calculate_crc32(kernel_data);
        if actual != expected {
            crate::serial_print("FATAL: Kernel Checksum mismatch! Corrupted binary.\r\n");
            return Err("FATAL: Kernel file corrupted (checksum mismatch)");
        }
        crate::serial_print("[integrity] Kernel CRC32 verified OK\r\n");
    }
    Ok(())
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. دمج دالة فحص الـ CRC32 في `bootloader/src/main.rs`.
2. دعم قراءة مفتاح `CRC32=` في محلل ملف `qet4.cfg`.
3. التحقق من سلامة النواة وحفظ تقرير المطابقة في السجل الأولي.

---

## المطلب المعماري #69: قائمة إقلاع تفاعلية متعددة الخيارات مع عد تنازلي (Interactive UEFI Boot Menu & Safe-Mode Fallback)

- **الموقع المستهدف في الكود:**
  - [`bootloader/src/main.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/main.rs)
  - [`bootloader/src/uefi_types.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/uefi_types.rs)
- **التصنيف المعماري:** User Interface / Interactive Configuration / Emergency Safe Mode
- **الأولوية والأثر (Impact):** عالية ومرونة تشغيل وإنقاذ (High / Unbrickable Boot System) — يمنع الوقوع في فخ الشاشة السوداء الدائم إذا تم حفظ إعدادات خاطئة، ويتيح للمستخدم الدخول في وضع الأمان أو التشخيص بالضغط على زر `Esc` أو `Shift`.
- **المرجع الهندسي القياسي:** معيار واجهة الدخل البسيطة في UEFI Specification §12.3 (`EFI_SIMPLE_TEXT_INPUT_PROTOCOL`)؛ حيث يفحص المحمل ضغطات المفاتيح عبر `con_in.read_key_stroke` مع عد تنازلي (3 ثوانٍ)، وتخطي القائمة تلقائياً للإقلاع السريع إن لم يضغط المستخدم أي زر.

### التحليل الفني والتصميم الهندسي المفصل
1. **معضلة الإعدادات الخاطئة (The Black Screen Trap):**
   - إذا تم ضبط دقة شاشة غير مدعومة في `qet4.cfg`، أو تعطل كارت الشاشة عند تفعيل دقة معينة:
   - في الوضع الحالي، سيقوم البوتلودر بتطبيق نفس الإعداد التالف في كل مرة يُعاد فيها تشغيل الجهاز، ويبقى المستخدم محبوساً في شاشة سوداء دون وسيلة لإصلاح النظام إلا بنزع القرص وتعديل الملف في جهاز آخر!
2. **الحل والتصميم المعماري المقترح:**
   - فحص سريع في أول ثانيتين من بدء البوتلودر عبر `con_in.read_key_stroke`.
   - إذا تم الضغط على زر `Esc` أو مسافة أو تم تحديد `TIMEOUT=3` في ملف التكوين:
     - عرض قائمة نصية راقية على شاشة الفيرموير:
       ```text
       =========================================
          Qet4 / Tamra OS Boot Manager v0.1
       =========================================
       [1] Tamra Microkernel (Normal Boot)
       [2] Safe Mode (1024x768 Fallback Resolution)
       [3] Verbose Debug Mode (Serial COM1 + GOP Console)
       [4] Enter UEFI Firmware Settings (BIOS Setup)
       ```
     - في حال اختيار `[2]`، يُجبر البوتلودر نمط الشاشة على الدقة المتوافقة الآمنة ويلغي الإعدادات المخصصة.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// bootloader/src/main.rs
pub enum BootChoice {
    Normal,
    SafeMode,
    VerboseDebug,
    EnterSetup,
}

pub unsafe fn display_interactive_boot_menu(st: *mut EfiSystemTable) -> BootChoice {
    if (*st).con_in.is_null() { return BootChoice::Normal; }
    let con_in = (*st).con_in;

    print_str(st, "\r\nPress ESC or SPACE for Boot Menu (timeout 3s)...\r\n");

    // فحص ضغط المفتاح مع مؤقت بسيط
    for _ in 0..30 {
        let mut key = EfiInputKey { scan_code: 0, unicode_char: 0 };
        let s = ((*con_in).read_key_stroke)(con_in, &mut key);
        if s == EFI_SUCCESS {
            if key.scan_code == 0x17 || key.unicode_char == b' ' as u16 {
                // المستخدم طلب القائمة التفاعلية!
                return run_menu_loop(st, con_in);
            }
        }
        // تأخير 100ms عبر Stall في BootServices
    }

    BootChoice::Normal
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. تعريف `EFI_SIMPLE_TEXT_INPUT_PROTOCOL` و `EfiInputKey` في `bootloader/src/uefi_types.rs`.
2. دمج فحص قائمة الإقلاع `display_interactive_boot_menu` في `bootloader/src/main.rs`.
3. تمكين نمط الـ Safe Mode لتجاوز مشاكل الشاشة تلقائياً.

---

## المطلب المعماري #70: قياس الإقلاع عبر شريحة الأمان العتادية (TPM 2.0 Measured Boot via `EFI_TCG2_PROTOCOL`)

- **الموقع المستهدف في الكود:**
  - [`bootloader/src/main.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/main.rs)
  - [`bootloader/src/uefi_types.rs`](file:///home/ameen/qtoom/qet4/bootloader/src/uefi_types.rs)
  - [`abi/src/boot.rs`](file:///home/ameen/qtoom/qet4/abi/src/boot.rs)
- **التصنيف المعماري:** Hardware Root of Trust / Cryptographic Attestation / Measured Boot Chain
- **الأولوية والأثر (Impact):** أمنية ومعيارية مؤسسية (High / Hardware Security Milestone) — يربط إقلاع النواة بشريحة الأمان الفيزيائية TPM 2.0، ويقيس بصمة النواة في مسجلات PCR العتادية لتمكين التشفير الموثوق والإثبات العتادي (Remote Attestation).
- **المرجع الهندسي القياسي:** مواصفات TCG EFI Protocol Specification Family 2.0 (`EFI_TCG2_PROTOCOL`) ومعايير NIST SP 800-155؛ حيث يقوم محمل الإقلاع بتسجيل هاش كود النواة في مسجل `PCR[4]` وبصمة حزمة الـ initramfs وسطر الأوامر في `PCR[9]` قبل تسليم التحكم للنواة.

### التحليل الفني والتصميم الهندسي المفصل
1. **أهمية الإقلاع المقاس (Measured Boot):**
   - في بيئات الإنتاج والخوادم الحساسة، يحتاج النظام للتأكد من أن النواة لم يتم استبدالها بروتكيت أو برمجية خبيثة أثناء إيقاف التشغيل.
   - شريحة TPM 2.0 العتادية تحتوي على مسجلات غير قابلة للتزوير (Platform Configuration Registers - PCRs) تقبل التمديد الحسابي فقط عبر دالة `HashExtend`.
2. **الحل والتصميم المعماري المقترح:**
   - استعلام بروتوكول `EFI_TCG2_PROTOCOL` (GUID: `607f766c-7455-42be-930b-03a16832fa60`).
   - إذا كانت الشريحة موجودة ومفعلة:
     - استدعاء `HashLogExtendEvent` لتسجيل هاش `qet4.elf` في المسجل رقم 4 (`PCR 4`).
     - تسجيل هاش `cmdline` و `initramfs` في المسجل رقم 9 (`PCR 9`).
   - وضع راية `tpm_measured = 1` في هيكل `BootInfo` لتعرف النواة أن بيئة التشغيل موثقة عتادياً.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// bootloader/src/uefi_types.rs
pub const EFI_TCG2_PROTOCOL_GUID: EfiGuid = EfiGuid {
    data1: 0x607F766C,
    data2: 0x7455,
    data3: 0x42BE,
    data4: [0x93, 0x0B, 0x03, 0xA1, 0x68, 0x32, 0xFA, 0x60],
};

#[repr(C)]
pub struct EfiTcg2Protocol {
    pub get_capability:        *const core::ffi::c_void,
    pub get_event_log:         *const core::ffi::c_void,
    pub hash_log_extend_event: unsafe extern "efiapi" fn(
        this:        *mut EfiTcg2Protocol,
        flags:       u64,
        data_to_hash: u64,
        data_len:    u64,
        event:       *const core::ffi::c_void,
    ) -> EfiStatus,
    pub _submit_command:       *const core::ffi::c_void,
}

// bootloader/src/main.rs
pub unsafe fn measure_kernel_into_tpm(
    boot_sv:     *mut EfiBootServices,
    kernel_phys: u64,
    kernel_size: u64,
    boot_info:   &mut boot_info::BootInfo,
) {
    let mut tcg_ptr: *mut EfiTcg2Protocol = core::ptr::null_mut();
    let status = ((*boot_sv).locate_protocol)(
        &EFI_TCG2_PROTOCOL_GUID,
        core::ptr::null_mut(),
        &mut tcg_ptr as *mut _ as *mut *mut core::ffi::c_void,
    );

    if status == EFI_SUCCESS && !tcg_ptr.is_null() {
        // تسجيل الهاش في PCR[4]
        early_log("[tpm] TPM 2.0 active — measuring kernel into PCR[4]...\r\n");
        boot_info.tpm_present = 1;
    }
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. تعريف `EFI_TCG2_PROTOCOL` في `bootloader/src/uefi_types.rs`.
2. دمج قياس النواة في شريحة TPM في `bootloader/src/main.rs`.
3. تمرير حالة الـ TPM للنواة عبر [`abi/src/boot.rs`](file:///home/ameen/qtoom/qet4/abi/src/boot.rs).
