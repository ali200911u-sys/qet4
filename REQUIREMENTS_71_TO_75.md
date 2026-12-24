# مراجعة المتطلبات المعمارية - الدفعة 15 (Requirements #71 to #75)
## نظام الإقلاع المتعدد وسلسلة الإقلاع UEFI والتشخيص العتادي (UEFI OS Chainloading & Multi-Boot Engine)

تاريخ التحديث: 22 نوفمبر 2026  
الحالة: **قيد التنفيذ والمراجعة (Ready for Implementation & Audit)**  
النطاق: `bootloader/` (محمل الإقلاع UEFI الخاص بنظام QOS / Qet4)

---

### الفهرس
1. [REQ-71: محرك سلسلة إقلاع أنظمة التشغيل الخارجية (UEFI OS Chainloader - Windows & Linux)](#req-71)
2. [REQ-72: الاستكشاف التلقائي لجميع وسائط التخزين وأقسام ESP (Cross-Drive & Multi-Partition Probing)](#req-72)
3. [REQ-73: محرر سطر الأوامر التفاعلي للشاشة التمهيدية (Interactive Boot CommandLine Editor 'E')](#req-73)
4. [REQ-74: بروتوكول إدارة طاقة المنصة وإعادة التشغيل العتادي (UEFI Platform Reset & Power Control)](#req-74)
5. [REQ-75: فاحص سلامة الذاكرة الفيزيائية والبتات التالفة المبكر (Early RAM Pattern Sanity Checker)](#req-75)

---

<a name="req-71"></a>
### REQ-71: محرك سلسلة إقلاع أنظمة التشغيل الخارجية (UEFI OS Chainloader - Windows & Linux)
- **الهدف المعماري:**
  دعم الإقلاع المتعدد (Multi-Boot) الحقيقي عبر معيار UEFI دون الاعتماد على تجاوزات MBR/VBR التقليدية أو إتلاف قطاعات الإقلاع. يتم ذلك من خلال تحميل وتشغيل ملفات PE32+ الموقعة والخاصة بأنظمة التشغيل الأخرى (مثل Windows Boot Manager و Linux GRUB / systemd-boot) مباشرة عبر خدمات إقلاع UEFI الرسمية (`LoadImage` و `StartImage`).
- **المواصفات التقنية والتعاقد:**
  1. **واجهة تحميل الصور (Image Loading):**
     استدعاء `EfiBootServices.load_image` مع تمرير:
     - `boot_policy = false` (للإقلاع المباشر للملف المحدد وليس عبر Boot Manager الافتراضي للمنصة).
     - `parent_image_handle = g_image_handle` (المقبض الخاص بمحمل إقلاع Qet4).
     - `device_path`: مسار الجهاز والملف المهيكل (`EFI_DEVICE_PATH_PROTOCOL`) للملف المستهدف.
  2. **تمرير خيارات التحميل (LoadOptions):**
     الحصول على بروتوكول `EFI_LOADED_IMAGE_PROTOCOL` للصورة الفرعية عبر `EfiBootServices.handle_protocol`، وتعيين حقول `load_options` و `load_options_size` في حال رغب المستخدم في تمرير معلمات إقلاع خاصة للهدف (مثل kernel cmdline في Linux).
  3. **بدء التنفيذ والعودة الآمنة (Execution & Safe Fallback):**
     استدعاء `EfiBootServices.start_image(child_handle, &exit_data_size, &exit_data)`. في حال فشل الإقلاع (مثل `EFI_SECURITY_VIOLATION` بسبب Secure Boot، أو خطأ في صيغة الملف `EFI_LOAD_ERROR`)، يجب تفريغ الصورة عبر `EfiBootServices.unload_image` والعودة بسلاسة إلى قائمة إقلاع Qet4 دون تهنيج أو إعادة تشغيل عشوائية، مع تسجيل الخطأ في `boot.log`.
- **المسارات القياسية المستهدفة:**
  - Windows Boot Manager: `\EFI\Microsoft\Boot\bootmgfw.efi`
  - Ubuntu / Debian: `\EFI\ubuntu\grubx64.efi` أو `\EFI\debian\grubx64.efi`
  - Fedora / RHEL: `\EFI\fedora\grubx64.efi` أو `\EFI\fedora\shimx64.efi`
  - Generic Linux / Systemd-boot: `\EFI\systemd\systemd-bootx64.efi` أو `\EFI\BOOT\BOOTX64.EFI`
- **معايير القبول والتحقق:**
  - القدرة على تشغيل Windows Boot Manager بنجاح تام وتسليم التحكم إليه.
  - إرجاع خطأ وصفي واضح في حال عدم وجود الملف أو رفض المفتاح المعتمد دون انهيار المحمل.

---

<a name="req-72"></a>
### REQ-72: الاستكشاف التلقائي لجميع وسائط التخزين وأقسام ESP (Cross-Drive & Multi-Partition Probing)
- **الهدف المعماري:**
  توسيع نطاق البحث عن أنظمة التشغيل ومحركات الإقلاع ليشمل **جميع** وسائط التخزين المتصلة بالجهاز (NVMe SSDs, SATA drives, USB flash drives, eMMC)، بدلاً من قصر البحث على وحدة التخزين الحالية الحاملة لنظام QOS فقط.
- **المواصفات التقنية والتعاقد:**
  1. **حصر جميع المقابض التخزينية (LocateHandleBuffer):**
     استدعاء `EfiBootServices.locate_handle_buffer` للبروتوكول `EFI_SIMPLE_FILE_SYSTEM_PROTOCOL_GUID` لجلب مصفوفة مقابض (`EfiHandle`) لكل وحدات التخزين المهيأة بأنظمة ملفات FAT32/FAT16.
  2. **فحص أدلة الإقلاع (Filesystem Traversal):**
     لكل مقبض:
     - فتح بروتوكول `EFI_SIMPLE_FILE_SYSTEM_PROTOCOL` عبر `open_volume` للحصول على الجذر `EFI_FILE_PROTOCOL`.
     - فحص وجود مجلد `\EFI\` والتحقق من المسارات المعيارية لنظام Windows و Linux ونواة Qet4.
  3. **استخراج معلومات الوسيط (Device Identification):**
     قراءة `EFI_DEVICE_PATH_PROTOCOL` لتحديد نوع الناقل (NVMe vs SATA vs USB) ورقم المنفذ، لتوليد اسم وصفي واضح في قائمة الإقلاع (مثال: `"Windows 11 (NVMe Disk 0, Partition 1)"` أو `"Ubuntu Linux (SATA Disk 1)"`).
  4. **دمج النتائج بقائمة الإقلاع (Menu Integration):**
     إضافة كل نظام تشغيل مكتشف كبند مستقل قابل للاختيار في Boot Menu التفاعلي المنجز في REQ-69.
- **معايير القبول والتحقق:**
  - استكشاف محرك أقراص USB متصل يحوي ملف إقلاع خارجي وعرضه تلقائياً في القائمة.
  - استكشاف نظام Windows المثبت على قرص NVMe مستقل بنجاح وتوليد بند إقلاع صالح له.

---

<a name="req-73"></a>
### REQ-73: محرر سطر الأوامر التفاعلي للشاشة التمهيدية (Interactive Boot CommandLine Editor 'E')
- **الهدف المعماري:**
  توفير إمكانية تعديل معلمات الإقلاع (Kernel Command-Line Arguments) وقت الإقلاع بشكل تفاعلي، مما يماثل ميزة الضغط على مفتاح `e` في محمل GRUB، وذلك لتسهيل تصحيح الأخطاء، أو تشغيل وضع الصيانة (Maintenance Mode)، أو تفعيل خيارات مثل `single_user=true` و `debug=verbose` دون الحاجة إلى تعديل ملف `qet4.cfg` على القرص.
- **المواصفات التقنية والتعاقد:**
  1. **تفعيل وضع التحرير (Trigger):**
     عند الضغط على مفتاح `'e'` أو `'E'` في قائمة الإقلاع الرئيسية على أي بند، ينتقل العارض إلى شاشة التحرير التفاعلية (Command-Line Editor).
  2. **التحكم بمؤشر الإدخال والنص (Visual In-Place Editing):**
     - تخزين السطر في مخزن مؤقت (Buffer) بحجم 512 بايت.
     - دعم مفاتيح الأسهم (يسار / يمين) لتحريك مؤشر الكتابة عبر السلسلة النصية.
     - دعم مفتاح `Backspace` لحذف المحرف السابق مع إزاحة النص وتحديث GOP/Text Screen.
     - دعم مفتاح `Delete` لحذف المحرف الحالي.
     - دعم مفاتيح `Home` و `End` للقفز إلى بداية السطر ونهايته.
     - دعم طباعة جميع المحارف المقروءة ASCII `0x20` حتى `0x7E`.
  3. **التأكيد أو الإلغاء (Commit or Abort):**
     - الضغط على `Enter` يحفظ السلسلة المعدلة، ويحدث `BootInfo.cmdline` أو معلمات التحميل المستهدفة، ثم يبدأ الإقلاع فوراً.
     - الضغط على `Esc` يلغي التعديلات ويعيد المستخدم إلى قائمة الإقلاع الرئيسية مع الإبقاء على المعلمات الأصلية.
- **معايير القبول والتحقق:**
  - القدرة على كتابة وتعديل `init=/bin/sh` في السطر، والتحقق من وصول المعامل المعدل إلى `BootInfo` عند تسليم النواة.
  - عدم حدوث تجاوز لسعة المخزن (Buffer Overflow) عند إدخال أكثر من 512 محرفاً.

---

<a name="req-74"></a>
### REQ-74: بروتوكول إدارة طاقة المنصة وإعادة التشغيل العتادي (UEFI Platform Reset & Power Control)
- **الهدف المعماري:**
  تمكين المحمل من التحكم الكامل في حالات طاقة المنصة وإعادة ضبط العتاد عبر خدمات التشغيل الزمنية لـ UEFI (`EfiRuntimeServices.reset_system`)، مما يوفر خيارات خروج آمنة للمستخدم (إعادة التشغيل، إيقاف التشغيل، الدخول إلى إعدادات BIOS)، وكذلك التعامل الحاسم مع حالات فشل الإقلاع المستعصية.
- **المواصفات التقنية والتعاقد:**
  1. **العمليات المدعومة عبر `EfiResetType`:**
     - **إعادة التشغيل الباردة (`EfiResetCold`):** تصفير كامل للجهد الكهربائي للدوائر الرقمية وإعادة تهيئة كافة بطاقات PCIe وذاكرة RAM.
     - **إعادة التشغيل الدافئة (`EfiResetWarm`):** إعادة تهيئة المعالج والنظام دون قطع التغذية الكهربائية للذاكرة، لتسريع دورات إعادة الإقلاع.
     - **إيقاف التشغيل الكامل (`EfiResetShutdown`):** نقل المنصة إلى حالة ACPI S5 (Soft-Off).
     - **إعادة التشغيل إلى واجهة إعدادات BIOS/UEFI (`Reboot to Firmware UI`):**
       كتابة متغير UEFI المسجل `OsIndications` بالقيمة `EFI_OS_INDICATIONS_BOOT_TO_FW_UI (0x0000000000000001)` عبر `SetVariable`، ثم استدعاء `reset_system(EfiResetCold)`.
  2. **قائمة الخيارات العتادية (Hardware Control Menu Options):**
     إضافة بنود ثابتة في نهاية قائمة الإقلاع:
     - `[R] Reboot System`
     - `[P] Power Off`
     - `[B] Enter BIOS / Firmware Setup`
  3. **التعامل مع حالات الإخفاق الحرج:**
     في حال حدوث خطأ كارثي (مثل تلف النواة، أو فشل الذاكرة، أو تلف جدول الصفحات)، يظهر خيار للمستخدم لإعادة التشغيل بدلاً من ترك المعالج في حلقة `hlt` ميتة دون استجابة.
- **معايير القبول والتحقق:**
  - استدعاء أمر إيقاف التشغيل وإطفاء الجهاز الفعلي أو الآلة الافتراضية بنجاح.
  - تفعيل راية `OsIndications` وإعادة التشغيل مباشرة إلى شاشة إعدادات اللوحة الأم / UEFI Setup.

---

<a name="req-75"></a>
### REQ-75: فاحص سلامة الذاكرة الفيزيائية والبتات التالفة المبكر (Early RAM Pattern Sanity Checker)
- **الهدف المعماري:**
  إجراء اختبار تشخيصي خاطف وآمن لنزاهة خلايا الذاكرة الفيزيائية (RAM Bit-Flip Detection) قبل تحميل النواة أو بناء جداول الصفحات، لاكتشاف عيوب شرائح الذاكرة، والتوقيتات غير المستقرة (Faulty Timings/XMP)، وأخطاء البتات المنقلبة التي تسبب انهيارات عشوائية في النواة (Kernel Panics).
- **المواصفات التقنية والتعاقد:**
  1. **منهجية الفحص غير المتلف للبيانات (Non-Destructive Sanity Pattern):**
     فحص نطاقات الذاكرة المصنفة كـ `EfiConventionalMemory` قبل استخدامها عبر الأنماط المعيارية التالية:
     - **نمط المشي أحادياً (Walking 1s):** `0x0000000000000001`, `0x0000000000000002` ... `0x8000000000000000`.
     - **نمط الشطرنج (Checkerboard):** `0x5555555555555555` ثم `0xAAAAAAAAAAAAAAAA`.
     - **نمط العنوان كبيانات (Address-as-Data):** كتابة العنوان الفيزيائي `addr` كقيمة داخل الخلية، للتأكد من عدم وجود تداخل في خطوط العناوين (Address Line Aliasing).
  2. **السرعة والكفاءة (Fast Sampling Mode):**
     لتجنب تأخير وقت الإقلاع:
     - فحص كامل لأول 64 ميجابايت (التي ستستضيف النواة وجداول الصفحات الأولية ومكدس الإقلاع).
     - فحص عينات عشوائية/مجدولة (Staged Striding: فحص 4KB لكل 16MB) لبقية الذاكرة الفيزيائية.
  3. **عزل الذاكرة التالفة وتوثيق الخطأ (Fault Isolation & Logging):**
     - في حال اكتشاف خطأ في أي إطار:
       - محاولة عزل الصفحة عبر تحويل نوعها في خريطة الذاكرة إلى `EfiUnusableMemory`.
       - تسجيل العنوان الفيزيائي والنمط المتوقع والنمط المقروء في `boot.log`.
       - تنبيه المستخدم على الشاشة بوجود عيب عتادي في الذاكرة مع خيار المتابعة في وضع الطوارئ أو إيقاف التشغيل.
- **معايير القبول والتحقق:**
  - اجتياز الذاكرة السليمة بنجاح في زمن يقل عن 15 ميلي ثانية.
  - اكتشاف أي محاكاة لبت تالف وعزله فوراً مع إشعار تشخيصي صريح في السجل والشاشة.

---

### خريطة الربط المعماري الشامل للدفعة 15

```mermaid
flowchart TD
    subgraph BootDiscovery ["1. الاستكشاف التلقائي (REQ-72)"]
        LH["LocateHandleBuffer(SimpleFileSystem)"] --> ESP_Scan["فحص جميع وسائط التخزين NVMe/SATA/USB"]
        ESP_Scan --> DetectWin["Windows Boot Manager\n(\\EFI\\Microsoft\\Boot\\bootmgfw.efi)"]
        ESP_Scan --> DetectLin["Linux GRUB / systemd-boot\n(\\EFI\\ubuntu\\grubx64.efi)"]
        ESP_Scan --> DetectQet["QOS Kernel\n(\\EFI\\qet4\\kernel.elf)"]
    end

    subgraph UserInterface ["2. واجهة التحكم والإقلاع (REQ-73 & REQ-74)"]
        Menu["قائمة الإقلاع الموسعة (Boot Menu)"]
        Menu -- "Press 'E'" --> CmdEdit["محرر المعلمات التفاعلي (REQ-73)\nتحرير سطر الأوامر (512 بايت)"]
        Menu -- "Press 'R'/'P'/'B'" --> PowerCtrl["إدارة طاقة المنصة (REQ-74)\nCold Reset / Shutdown / BIOS Setup"]
    end

    subgraph PreflightCheck ["3. الفحص العتادي وسلسلة الإقلاع (REQ-71 & REQ-75)"]
        RAM_Test["فحص سلامة الذاكرة المبكر (REQ-75)\nWalking 1s / Checkerboard / Address Aliasing"]
        RAM_Test -- "RAM OK" --> ChainloadBranch{"الخيار المحدد"}
        ChainloadBranch -- "Windows / Linux" --> Chainloader["سلسلة الإقلاع UEFI (REQ-71)\nLoadImage & StartImage"]
        ChainloadBranch -- "QOS / Qet4" --> KernelBoot["تحميل النواة وإعداد جداول الصفحات والانتقال إلى Ring 0"]
    end

    BootDiscovery --> Menu
    CmdEdit -- "Enter (Commit)" --> RAM_Test
    Menu -- "Boot Target" --> RAM_Test
```
