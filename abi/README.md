# 📜 `qet4_abi` — عقد الواجهة الثنائية الموحد (System ABI)

> **المسار:** `abi/`  
> **النوع:** مكتبة مجردة تماماً (`no_std`)  
> **الترخيص:** LicenseRef-Custom (Qet4 Custom License)  
> **الاعتماديات الخارجية:** صفر (`[dependencies]` فارغة)

---

## 📌 نبذة عامة والوظيفة الهندسية (Overview & Architectural Role)

حزمة `qet4_abi` هي **المصدر الوحيد للحقيقة (Single Source of Truth)** للاتصال والتوافق الثنائي بين **محمل الإقلاع (UEFI Bootloader)** و**نواة النظام (`kernel`)**.

في أنظمة الميكروكرنل، يُعد انتقال التحكم من بيئة الـ Firmware إلى النواة من أخطر المراحل؛ لذا صُممت هذه المكتبة بأسلوب C-ABI ثابت وصارم (`#[repr(C)]`) لضمان عدم حدوث أي غموض أو اختلاف في تخطيط الذاكرة (Memory Layout) بين المترجمين أو أوضاع التشغيل المختلفة.

```mermaid
flowchart LR
    subgraph Bootloader["محمل الإقلاع (UEFI Bootloader)"]
        BL_BUILD["بناء وتعبئة BootInfo"]
        BL_REGIONS["تجميع ودمج خرائط الذاكرة"]
        BL_GOP["ضبط شاشة Framebuffer"]
        BL_ACPI["اكتشاف ACPI RSDP"]
    end

    subgraph ABI["qet4_abi (العقد الموحد)"]
        BOOT_INFO["struct BootInfo\n(repr(C) ثابت بالبايت)"]
        LAYOUT["layout.rs\n(الحدود الفيزيائية 32MB)"]
        VALIDATE["BootInfo::validate()\n(صمام الأمان الحسابي)"]
    end

    subgraph Kernel["نواة النظام (Qet4 Microkernel)"]
        K_ENTRY["kernel_main_uefi(boot_info)"]
        K_VAL["فحص validate() أولاً"]
        K_PMM["تهيئة الذاكرة الفيزيائية PMM"]
        K_DRV["تشغيل شاشة Framebuffer"]
        K_SMP["إيقاظ أنوية المعالج عبر ACPI"]
    end

    BL_BUILD --> BOOT_INFO
    BL_REGIONS --> BOOT_INFO
    BL_GOP --> BOOT_INFO
    BL_ACPI --> BOOT_INFO

    BOOT_INFO -->|عبر مسجل RDI| K_ENTRY
    K_ENTRY --> K_VAL
    K_VAL --> K_PMM
    K_VAL --> K_DRV
    K_VAL --> K_SMP
```

---

## 🗺️ التخطيط المكاني والحدود الفيزيائية (`layout.rs`)

يحسم ملف `src/layout.rs` حدود الذاكرة للنواة المشتركة بين البوتلودر والكرنل:

| الثابت (`Constant`) | القيمة | الوصف الهندسي |
| :--- | :--- | :--- |
| `PAGE_SIZE` | `4096` (4KB) | حجم صفحة الذاكرة القياسية لمعمارية x86_64. |
| `LEGACY_AREA_END` | `0x10_0000` (1MB) | نهاية نطاق عتاد الـ BIOS والـ VGA القديم. |
| `KERNEL_AREA_START`| `0x10_0000` (1MB) | بداية النطاق الفيزيائي المسموح لتحميل النواة. |
| `KERNEL_AREA_END` | `0x200_0000` (32MB) | **الحد الفيزيائي الموحد لنهاية النواة**؛ أي مقطع يتجاوز 32MB يُرفض فوراً. |
| `MAX_MEMORY_REGIONS`| `256` | سعة جدول مناطق الذاكرة في `BootInfo` (تغطي كافة أجهزة UEFI الحديثة). |

### صمامات أمان وقت الترجمة (Compile-time Asserts)
يتضمن الكود فحصاً ذاتياً أثناء تصريف البرنامج يمنع بناء النظام إذا اختلت هذه الشروط:
```rust
assert!(KERNEL_AREA_START < KERNEL_AREA_END);
assert!(KERNEL_AREA_START % PAGE_SIZE == 0);
assert!(KERNEL_AREA_END % PAGE_SIZE == 0);
assert!(LEGACY_AREA_END % PAGE_SIZE == 0);
```

---

## 📦 بنية الإقلاع الموحدة (`BootInfo`) وتخطيط الذاكرة

بنية `BootInfo` تخضع لمعيار `repr(C)` بتوزيع بايتات دقيق ومحاذاة لا تتغير:

```text
الإزاحة (Offset)    الحقل (Field)              النوع (Type)           الحجم (Size)
[0x0000]           magic                      u64                    8 bytes  ("qet4boot")
[0x0008]           abi_version                u32                    4 bytes  (الإصدار: 1)
[0x000C]           struct_size                u32                    4 bytes  (sizeof(BootInfo))
[0x0010]           region_count               u32                    4 bytes  (عدد المناطق الفعلي)
[0x0014]           _pad1                      u32                    4 bytes  (حشو للمحاذاة)
[0x0018]           regions                    [MemoryRegion; 256]    6144 bytes (256 × 24B)
[0x1818]           fb_present                 u32                    4 bytes  (1 = شاشة موجودة)
[0x181C]           _pad2                      u32                    4 bytes  (حشو للمحاذاة)
[0x1820]           fb                         FramebufferInfo        24 bytes (معلومات الشاشة)
[0x1838]           acpi_rsdp                  u64                    8 bytes  (مؤشر جدول ACPI)
[0x1840]           bootloader_kind            BootloaderKind         4 bytes  (Uefi = 2)
[0x1844]           _pad3                      u32                    4 bytes  (حشو نهائي)
-----------------------------------------------------------------------------------------
الحجم الإجمالي للبنية: 6216 بايت بدقة متناهية ومحاذاة تامة.
```

---

## 🛡️ آليات الدفاع وصمامات الأمان في الكود

### 1. القيمة السحرية ورقم الإصدار
* **`BOOT_MAGIC` = `0x746F_6F62_3474_6571`**: تمثيل Little-Endian للكلمة `"qet4boot"`. تضمن عدم إقلاع النواة إذا تم تمرير مؤشر خاطئ أو ذاكرة تالفة.
* **`ABI_VERSION` = `1`**: يضمن توافق البوتلودر والكرنل وتفادي تباين الهياكل.

### 2. منع السلوك غير المعرّف في قراءة الذاكرة (UB Prevention)
في هيكل `MemoryRegion` (البالغ حجمه 24 بايت بالضبط):
```rust
pub struct MemoryRegion {
    pub base:     u64,
    pub length:   u64,
    pub kind_raw: u32,
    pub _pad:     u32,
}
```
* تم استخدام `kind_raw: u32` بدلاً من وضع `enum MemoryKind` مباشرة في الهيكل؛ لأن وصول رقم نوع غير معروف من الفيرموير (UEFI Firmware) قد يؤدي إلى **Undefined Behavior** في Rust.
* يتم التحويل عبر الدالة الآمنة `pub fn kind(&self) -> Option<MemoryKind>` التي تُرجع `None` إذا كان النوع مجهولاً لتقوم النواة بمعاملته كـ `Reserved` احترازياً.

### 3. خوارزمية الدمج التلقائي للمناطق المتجاورة (`add_region`)
يقوم البوتلودر بإضافة مناطق الذاكرة عبر دالة `add_region()`:
* تفحص الدالة ما إذا كانت المنطقة الجديدة ملاصقة للمنطقة السابقة ولها نفس النوع الفيزيائي (`prev_end == base && prev_kind == kind`).
* في حال التطابق، تُدمج المنطقتان تلقائياً في منطقة واحدة ممتدة، مما يوفر مساحة الجدول ويقلل التشتت (Fragmentation).
* جميع العمليات الحسابية محمية بـ `checked_add` لمنع الالتفاف الحسابي (Integer Overflow).

### 4. الفحص الدفاعي الشامل (`BootInfo::validate()`)
تستدعي النواة دالة `validate()` في أول سطر تنفيذي، وتفحص:
1. مطابقة `magic == BOOT_MAGIC`.
2. مطابقة `abi_version == ABI_VERSION`.
3. مطابقة `struct_size == sizeof(BootInfo)`.
4. عدم تجاوز `region_count <= 256`.
5. خلو كافة المناطق من الالتفاف الحسابي (`base + length <= u64::MAX`).

---

## 🛠️ كيفية الاستخدام

### من طرف محمل الإقلاع (`bootloader`):
```rust
use qet4_abi::boot::{BootInfo, MemoryKind, FramebufferInfo, BootloaderKind};

let mut boot_info = BootInfo::empty();

// إضافة مناطق الذاكرة
boot_info.add_region(0x10_0000, 0x100_0000, MemoryKind::Free)?;

// ضبط الشاشة
boot_info.set_framebuffer(fb_info);

// تمرير المؤشر إلى النواة عبر مسجل RDI
let entry_fn: extern "sysv64" fn(*const BootInfo) -> ! = ...;
entry_fn(&boot_info);
```

### من طرف النواة (`kernel`):
```rust
use qet4_abi::boot::BootInfo;

#[no_mangle]
pub extern "sysv64" fn kernel_main_uefi(boot_info: *const BootInfo) -> ! {
    let boot_info = unsafe { &*boot_info };
    
    // أول خطوة إلزامية: التحقق من صحة العقد
    boot_info.validate().expect("ABI BootInfo validation failed!");

    // قراءة المناطق لتهيئة الـ PMM
    for region in boot_info.regions() {
        // تهيئة الذاكرة الفيزيائية
    }
    
    loop {}
}
```
