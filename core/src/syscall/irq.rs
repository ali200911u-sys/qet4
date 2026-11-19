// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # syscall/irq.rs — توجيه مقاطعات العتاد + وصول الأجهزة (المرحلة ⑧)
///
/// 8.1: SYS_IRQ_LISTEN, SYS_IRQ_ACK
/// 8.2: SYS_PORT_IO (بقائمة بيضاء إلزامية), SYS_DEV_MAP

use crate::sched;

// ── 8.1 IRQ Registration ─────────────────────────────────────────────

/// sys_irq_listen(irq_num: u64, signal_bit: u64) → 0 | u64::MAX
///
/// يُسجّل العملية الحالية لاستقبال signal_bit عند حدوث IRQ n.
/// IRQ 0 (Timer) محمي — يُعيد خطأ.
pub fn sys_irq_listen(irq_num: u64, signal_bit: u64) -> u64 {
    let valid = matches!(irq_num, 1..=15 | 32..=63);
    if !valid { return u64::MAX; }
    if signal_bit == 0 || signal_bit.count_ones() != 1 { return u64::MAX; } // bit واحدة فقط

    let slot = sched::current_slot();

    // P64-fix: فحص CapType::Irq مع target=irq_num — إلزامي قبل التسجيل
    // يمنع أي عملية بدون صلاحية IRQ صريحة من تسجيل نفسها كمستمعة
    // CapType::Irq مع target=irq_num مُمنوح فقط لبرامج التشغيل المصرح لها
    let has_irq_cap = unsafe {
        let tasks = sched::tasks_ptr();
        match &(*tasks)[slot] {
            Some(t) => crate::cap::lookup_cap_target(
                &t.caps,
                crate::cap::CapType::Irq,
                irq_num,
                crate::cap::CAP_READ,
            ),
            None => false,
        }
    };
    if !has_irq_cap { return u64::MAX; } // EACCES — لا صلاحية IRQ لهذا الرقم

    unsafe { crate::irq::register_listener(irq_num as u8, slot, signal_bit) }
}

/// sys_irq_ack(irq_num: u64) → 0 | u64::MAX
///
/// يُفعّل IRQ n مرة أخرى بعد انتهاء الـ driver من القراءة.
/// P15-fix: استبدال pic::unmask_irq (PIC معطّل) بـ irq::ack_irq (I/O APIC حقيقي).
/// irq::ack_irq تُحدّث IrqTable وترفع الحجب عتادياً عبر ioapic::unmask_irq.
/// P98-fix: إضافة فحص CapType::Irq مع target=irq_num — يمنع هجوم Interrupt Storm DoS
/// الذي يُمكّن أي عملية غير مميزة من رفع الحجب عن مقاطعات لا تملكها.
pub fn sys_irq_ack(irq_num: u64) -> u64 {
    let valid = matches!(irq_num, 1..=15 | 32..=63);
    if !valid { return u64::MAX; }

    // P98-fix: تحقق من صلاحية IRQ مع target=irq_num وحقوق CAP_WRITE
    // فقط المستمع المُسجَّل الذي يملك Irq cap صريحة يمكنه إرسال ACK
    let caller_slot = sched::current_slot();
    let has_irq_cap = unsafe {
        let tasks = sched::tasks_ptr();
        match &(*tasks)[caller_slot] {
            Some(t) => crate::cap::lookup_cap_target(
                &t.caps,
                crate::cap::CapType::Irq,
                irq_num,
                crate::cap::CAP_WRITE,
            ),
            None => false,
        }
    };
    if !has_irq_cap { return u64::MAX; } // EACCES — لا صلاحية ACK لهذا IRQ

    // تحقق إضافي: المستدعي يجب أن يكون المُسجَّل فعلياً كمستمع لهذا IRQ في IrqTable
    let is_registered_listener = {
        let table = crate::irq::IRQ_TABLE.lock();
        match table.entry(irq_num as usize) {
            Some(e) => e.is_registered && e.slot == caller_slot,
            None    => false,
        }
    };
    if !is_registered_listener { return u64::MAX; } // EPERM — ليس المستمع المُسجَّل

    unsafe { crate::irq::ack_irq(irq_num as u8) }
}

// ── 8.2 Port I/O (Whitelist فقط) ────────────────────────────────────

/// قائمة المنافذ المسموح بها لـ SYS_PORT_IO
///
/// ⚠️ فخ حرج: أي منفذ خارج القائمة = EACCES
/// الإصلاح (P13): حُذفت منافذ PCI Config Space (0xCF8/0xCFC) من القائمة العامة.
/// الوصول لـ PCI يقتصر على خادم متخصص يمتلك DeviceMap cap — أي تطبيق
/// يكتب 0xCF8/0xCFC يستطيع تعديل BARs وتفعيل Bus Mastering → DMA إلى ذاكرة النواة.
fn port_is_allowed(port: u16) -> bool {
    matches!(port,
        0x60 | 0x64              // PS/2 Keyboard + Controller
        | 0x3F8..=0x3FF          // Serial COM1
        // 0xCF8 | 0xCFC: PCI Config Space — محذوف (P13): يتطلب DeviceMap cap حصرياً
    )
}

/// sys_port_io(port: u64, val: u64, is_write: u64, width: u64) → قيمة | 0 | u64::MAX
///
/// width=0 → u8 (inb/outb)  | width=1 → u16 | width=2 → u32 — ⑯ NVMe PCI
/// is_write=0: قراءة → إرجاع القيمة
/// is_write=1: كتابة val على port → 0
pub fn sys_port_io(port: u64, val: u64, is_write: u64, width: u64) -> u64 {
    // الإصلاح (P13): فحص CapType::Io إلزامي قبل أي تحقق من القائمة البيضاء.
    // يمنع أي عملية بدون صلاحية I/O من استدعاء inb/outb — بما فيها 0x64 Keyboard Reset.
    // P133-fix: فرض CAP_WRITE عند الكتابة وCAP_READ عند القراءة — قبل هذا الإصلاح
    // كان يكفي CAP_READ للكتابة على العتاد → إعادة تشغيل الجهاز عبر منفذ 0x64.
    let slot = sched::current_slot();
    let required_right = if is_write != 0 { crate::cap::CAP_WRITE } else { crate::cap::CAP_READ };
    let has_io = unsafe { sched::check_cap(slot, crate::cap::CapType::Io, required_right) };
    if !has_io { return u64::MAX; } // EACCES — لا صلاحية Io كافية

    let p = port as u16;

    // P180-fix: فحص كل بايت في النطاق [p .. p + width_bytes) وليس p فقط.
    // بدون هذا الفحص: outl(0x3FF, val) يكتب 4 بايت تمتد إلى 0x400..0x402
    // (سجلات ACPI Power Management) متجاوزاً القائمة البيضاء كلياً.
    // يتطابق مع ثغرة Xen XSA-121 / CVE-2015-2752 (Multi-Byte I/O Port Escaping).
    let width_bytes: u16 = match width {
        2 => 4, // outl/inl = 32-bit = 4 bytes
        1 => 2, // outw/inw = 16-bit = 2 bytes
        _ => 1, // outb/inb = 8-bit  = 1 byte
    };
    // تفادي الالتفاف المعماري (wrap-around عند 0xFFFF)
    let end_port = match p.checked_add(width_bytes - 1) {
        Some(e) => e,
        None => return u64::MAX, // 0xFFFF + 3 يلتف → رفض
    };
    for check_port in p..=end_port {
        if !port_is_allowed(check_port) {
            return u64::MAX; // EACCES — أحد البايتات خارج القائمة البيضاء
        }
    }

    unsafe {
        if is_write != 0 {
            match width {
                2 => crate::arch::current::io::outl(p, val as u32),
                1 => crate::arch::current::io::outw(p, val as u16),
                _ => crate::arch::current::io::outb(p, val as u8),
            }
            0
        } else {
            match width {
                2 => crate::arch::current::io::inl(p) as u64,
                1 => crate::arch::current::io::inw(p) as u64,
                _ => crate::arch::current::io::inb(p) as u64,
            }
        }
    }
}

// ── 8.2 Device Memory Map ────────────────────────────────────────────

/// sys_dev_map(phys_addr: u64, size_bytes: u64, virt_hint: u64) → عنوان افتراضي | u64::MAX
///
/// يربط MMIO region بفضاء العملية الحالية كـ uncacheable (PTE_PCD).
/// virt_hint: عنوان افتراضي مقترح — يُستخدم كما هو لو كان صالحاً.
/// حالياً: يربط في العنوان الافتراضي المقترح مباشرة (بدون vma allocator).
pub fn sys_dev_map(phys_addr: u64, size_bytes: u64, virt_hint: u64) -> u64 {
    use crate::mm::vmm::{map_page_in, PTE_WRITABLE, PTE_USER, PTE_PCD, PTE_NO_EXEC};
    use crate::mm::PAGE_SIZE;
    use crate::mm::layout::{USER_CODE_BASE, USER_SPACE_END};
    use crate::cap::{CapType, CAP_WRITE};
    use qet4_abi::layout::KERNEL_AREA_END;

    // 1. فحص القدرة — CapType::DeviceMap + CAP_WRITE إلزامي قبل أي شيء آخر
    //    P134-fix: استبدال check_cap الأعمى بـ lookup_cap_target الذي يتحقق من
    //    أن phys_base يطابق cap.target — يمنع مشغلاً مُرخَّصاً لشاشته من ربط سجلات NVMe.
    let slot = sched::current_slot();
    let phys_base = phys_addr & !0xFFF;
    let allowed = unsafe {
        let tasks = sched::tasks_ptr();
        match &(*tasks)[slot] {
            Some(t) => crate::cap::lookup_cap_target(
                &t.caps,
                CapType::DeviceMap,
                phys_base,
                CAP_WRITE,
            ),
            None => false,
        }
    };
    if !allowed { return u64::MAX; } // EACCES — لا صلاحية DeviceMap لهذا العنوان الفيزيائي

    if size_bytes == 0 { return u64::MAX; }
    if virt_hint == 0  { return u64::MAX; }

    // ⑥ فحص صارم: [USER_CODE_BASE, USER_SPACE_END) فقط
    let virt_base = virt_hint & !0xFFF;
    let pages = ((size_bytes + PAGE_SIZE as u64 - 1) / PAGE_SIZE as u64) as usize;
    let virt_end = virt_base.saturating_add(pages as u64 * PAGE_SIZE as u64);

    if virt_base < USER_CODE_BASE { return u64::MAX; } // تحت مساحة المستخدم
    if virt_end  > USER_SPACE_END { return u64::MAX; } // يتجاوز نحو مكدسات النواة

    // 2. فحص نطاق العنوان الفيزيائي — رفض أي عنوان داخل نطاق النواة [0, KERNEL_AREA_END)
    //    يمنع ربط كود النواة أو بياناتها أو جداول صفحاتها كصفحات قابلة للكتابة
    //    KERNEL_AREA_END = 0x200_0000 (32MB) — المصدر: qet4_abi::layout
    if phys_base < KERNEL_AREA_END { return u64::MAX; } // EFAULT — نطاق النواة محمي

    // P61-fix: حجب نطاق APIC الحرج لمنع userspace من الكتابة المباشرة على LAPIC/IOAPIC
    // IOAPIC: 0xFEC0_0000 .. 0xFECF_FFFF
    // LAPIC:  0xFEE0_0000 .. 0xFEEF_FFFF
    // نغطي النطاق الكامل: 0xFEC0_0000 .. 0xFEF0_0000 (بهامش أمان)
    // الكتابة على LAPIC (EOI, TPR, ICR) = تحكم كامل في المقاطعات = Privilege Escalation
    const APIC_BLOCK_START: u64 = 0xFEC0_0000;
    const APIC_BLOCK_END:   u64 = 0xFEF0_0000;
    let phys_end = phys_base.saturating_add(pages as u64 * PAGE_SIZE as u64);
    if phys_base < APIC_BLOCK_END && phys_end > APIC_BLOCK_START {
        return u64::MAX; // EACCES — نطاق APIC محجوز للنواة حصراً
    }

    let flags = PTE_WRITABLE | PTE_USER | PTE_PCD | PTE_NO_EXEC;

    unsafe {
        let tasks = sched::tasks_ptr();
        let cr3 = if let Some(t) = &(*tasks)[slot] {
            t.aspace_root
        } else {
            return u64::MAX;
        };

        for i in 0..pages {
            let p = phys_base + (i * PAGE_SIZE) as u64;
            let v = virt_base + (i * PAGE_SIZE) as u64;
            if map_page_in(cr3, v, p, flags).is_err() {
                // P134-fix: تراجع كامل — فك ربط الصفحات 0..i التي تم ربطها بالفعل
                // بدون هذا: تبقى صفحات يتيمة في فضاء العناوين ← Double-Free/تسريب ذاكرة عند موت العملية
                for j in 0..i {
                    let v_unmap = virt_base + (j * PAGE_SIZE) as u64;
                    crate::mm::vmm::unmap_page_in(cr3, v_unmap);
                }
                return u64::MAX;
            }
        }
    }

    virt_hint
}
