// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # جدول الواصفات العام (GDT) + مقطع حالة المهمة (TSS)
///
/// ## لماذا GDT جديد؟
/// الـ GDT القديم (في Assembly) يحتوي Null + Kernel Code فقط.
/// للانتقال لـ Ring 3 نحتاج: Kernel Data + User Code + User Data + TSS.
///
/// ## ترتيب الإدخالات (حرج لـ sysret!)
/// | Idx | Selector | الوصف        | DPL |
/// |-----|----------|-------------|-----|
/// | 0   | 0x00     | Null        | -   |
/// | 1   | 0x08     | Kernel Code | 0   |
/// | 2   | 0x10     | Kernel Data | 0   |
/// | 3   | 0x18     | User Data   | 3   |
/// | 4   | 0x20     | User Code   | 3   |
/// | 5-6 | 0x28     | TSS (128b)  | 0   |
///
/// User Data قبل User Code لأن sysret تحسب:
///   SS = STAR[63:48] + 8,  CS = STAR[63:48] + 16

use core::mem::size_of;

pub const KERNEL_CS: u16 = 0x08;
pub const KERNEL_DS: u16 = 0x10;
pub const TSS_SEL: u16   = 0x28;

/// مكدس Double Fault منفصل (IST1 — 8KB)
#[repr(align(16))]
struct IstStack([u8; 8192]);

static DOUBLE_FAULT_STACK: crate::sync::SyncCell<IstStack> = crate::sync::SyncCell::new(IstStack([0; 8192])); // IST1 = #DF
static NMI_STACK:          crate::sync::SyncCell<IstStack> = crate::sync::SyncCell::new(IstStack([0; 8192])); // IST2 = NMI
static MC_STACK:           crate::sync::SyncCell<IstStack> = crate::sync::SyncCell::new(IstStack([0; 8192])); // IST3 = #MC

/// ⑰ مكدسات IST per-AP — P17-fix: كل AP يحصل على مكدسات طوارئ مستقلة
/// BSP يستخدم DOUBLE_FAULT_STACK / NMI_STACK / MC_STACK أعلاه
/// APs يستخدمون AP_IST_STACKS[cpu_id - 1] لتجنب الصفر (cpu_id=0 هو BSP)
#[repr(C, align(16))]
struct ApIstStacks {
    df_stack:  [u8; 8192], // IST1 = #DF
    nmi_stack: [u8; 8192], // IST2 = NMI
    mc_stack:  [u8; 8192], // IST3 = #MC
}

static AP_IST_STACKS: crate::sync::SyncCell<[ApIstStacks; MAX_CPUS]> = {
    const ZERO_STACKS: ApIstStacks = ApIstStacks {
        df_stack:  [0u8; 8192],
        nmi_stack: [0u8; 8192],
        mc_stack:  [0u8; 8192],
    };
    crate::sync::SyncCell::new([ZERO_STACKS; MAX_CPUS])
};

/// TSS — مكدس الطوارئ وحالات النواة (مُغلَّف بـ SyncCell لتحديث rsp0 بأمان)
#[repr(C, packed)]
pub struct Tss {
    _reserved0: u32,
    pub rsp0_low: u32,    // أهم حقل! مكدس النواة عند Ring3→Ring0
    pub rsp0_high: u32,
    pub rsp1_low: u32,
    pub rsp1_high: u32,
    pub rsp2_low: u32,
    pub rsp2_high: u32,
    _reserved1: u64,
    pub ist1_low: u32,    // مكدس Double Fault
    pub ist1_high: u32,
    pub ist2_low: u32,
    pub ist2_high: u32,
    pub ist3_low: u32,
    pub ist3_high: u32,
    pub ist4_low: u32,
    pub ist4_high: u32,
    pub ist5_low: u32,
    pub ist5_high: u32,
    pub ist6_low: u32,
    pub ist6_high: u32,
    pub ist7_low: u32,
    pub ist7_high: u32,
    _reserved2: u64,
    _reserved3: u16,
    pub iopb_offset: u16,
}

#[no_mangle]
pub static TSS: crate::sync::SyncCell<Tss> = crate::sync::SyncCell::new(Tss {
    _reserved0: 0,
    rsp0_low: 0, rsp0_high: 0,
    rsp1_low: 0, rsp1_high: 0,
    rsp2_low: 0, rsp2_high: 0,
    _reserved1: 0,
    ist1_low: 0, ist1_high: 0,
    ist2_low: 0, ist2_high: 0,
    ist3_low: 0, ist3_high: 0,
    ist4_low: 0, ist4_high: 0,
    ist5_low: 0, ist5_high: 0,
    ist6_low: 0, ist6_high: 0,
    ist7_low: 0, ist7_high: 0,
    _reserved2: 0, _reserved3: 0,
    iopb_offset: size_of::<Tss>() as u16,
});

/// ⑥ Per-CPU TSS — كل AP يحصل على TSS مستقل تماماً
/// MAX_CPUS = 16 (كافي لِ QEMU بـ -smp 16)
const MAX_CPUS: usize = 16;

#[repr(C, align(16))]
struct TssEntry(Tss);

static TSS_PER_CPU: crate::sync::SyncCell<[TssEntry; MAX_CPUS]> = {
    const ZERO_TSS: TssEntry = TssEntry(Tss {
        _reserved0: 0,
        rsp0_low: 0, rsp0_high: 0,
        rsp1_low: 0, rsp1_high: 0,
        rsp2_low: 0, rsp2_high: 0,
        _reserved1: 0,
        ist1_low: 0, ist1_high: 0,
        ist2_low: 0, ist2_high: 0,
        ist3_low: 0, ist3_high: 0,
        ist4_low: 0, ist4_high: 0,
        ist5_low: 0, ist5_high: 0,
        ist6_low: 0, ist6_high: 0,
        ist7_low: 0, ist7_high: 0,
        _reserved2: 0, _reserved3: 0,
        iopb_offset: size_of::<Tss>() as u16,
    });
    crate::sync::SyncCell::new([ZERO_TSS; MAX_CPUS])
};

static GDT_PER_CPU: crate::sync::SyncCell<[[u64; 7]; MAX_CPUS]> =
    crate::sync::SyncCell::new([[0u64; 7]; MAX_CPUS]);

/// تحديث TSS.rsp0 — يُستدعى عند كل context switch
pub unsafe fn set_tss_rsp0(kernel_stack: u64) {
    let tss = &mut *TSS.get();
    tss.rsp0_low = kernel_stack as u32;
    tss.rsp0_high = (kernel_stack >> 32) as u32;
}

/// تحديث rsp0 لـ Per-CPU TSS لـ AP محدد
pub unsafe fn set_ap_tss_rsp0(cpu_id: usize, kernel_stack: u64) {
    if cpu_id < MAX_CPUS {
        let tss_per_cpu = &mut *TSS_PER_CPU.get();
        tss_per_cpu[cpu_id].0.rsp0_low  = kernel_stack as u32;
        tss_per_cpu[cpu_id].0.rsp0_high = (kernel_stack >> 32) as u32;
    }
}

// ── GDT ──────────────────────────────────────────────────────────────

#[repr(C, packed)]
struct GdtPointer {
    limit: u16,
    base: u64,
}

/// 7 إدخالات: Null + KCode + KData + UData + UCode + TSS(2 entries)
static GDT: crate::sync::SyncCell<[u64; 7]> = crate::sync::SyncCell::new([0; 7]);

pub unsafe fn init(kernel_stack: u64) {
    let df_top  = (*DOUBLE_FAULT_STACK.get()).0.as_ptr().add(8192) as u64;
    let nmi_top = (*NMI_STACK.get()).0.as_ptr().add(8192)          as u64;
    let mc_top  = (*MC_STACK.get()).0.as_ptr().add(8192)           as u64;
    let tss = &mut *TSS.get();
    tss.ist1_low  = df_top  as u32;
    tss.ist1_high = (df_top  >> 32) as u32;  // IST1 = #DF
    tss.ist2_low  = nmi_top as u32;
    tss.ist2_high = (nmi_top >> 32) as u32;  // IST2 = NMI
    tss.ist3_low  = mc_top  as u32;
    tss.ist3_high = (mc_top  >> 32) as u32;  // IST3 = #MC
    set_tss_rsp0(kernel_stack);

    let tss_addr = TSS.get() as *const Tss as u64;
    let tss_size = (size_of::<Tss>() - 1) as u64;

    // بناء GDT
    let gdt = &mut *GDT.get();
    gdt[0] = 0;                                           // Null
    gdt[1] = 0x00AF_9A00_0000_FFFF;  // Kernel Code: L=1, D=0, P=1, DPL=0, Type=Execute/Read
    gdt[2] = 0x00CF_9200_0000_FFFF;  // Kernel Data: P=1, DPL=0, Type=Read/Write
    gdt[3] = 0x00CF_F200_0000_FFFF;  // User Data:   P=1, DPL=3, Type=Read/Write
    gdt[4] = 0x00AF_FA00_0000_FFFF;  // User Code:   L=1, D=0, P=1, DPL=3, Type=Execute/Read

    // TSS descriptor (128-bit = إدخالين)
    let tss_low: u64 =
        (tss_size & 0xFFFF)                       // Limit 15:0
        | ((tss_addr & 0xFFFF) << 16)             // Base 15:0
        | (((tss_addr >> 16) & 0xFF) << 32)       // Base 23:16
        | (0x89u64 << 40)                         // Type=Available TSS, P=1
        | (((tss_size >> 16) & 0xF) << 48)        // Limit 19:16
        | (((tss_addr >> 24) & 0xFF) << 56);      // Base 31:24
    let tss_high: u64 = tss_addr >> 32;            // Base 63:32

    gdt[5] = tss_low;
    gdt[6] = tss_high;

    // تحميل GDT
    let gdt_ptr = GdtPointer {
        limit: (gdt.len() * 8 - 1) as u16,
        base: gdt.as_ptr() as u64,
    };

    core::arch::asm!(
        "lgdt [{}]",
        in(reg) &gdt_ptr,
        options(readonly, nostack, preserves_flags)
    );

    // إعادة تحميل CS عبر far return
    core::arch::asm!(
        "push {kcs}",
        "lea {tmp}, [rip + 2f]",
        "push {tmp}",
        "retfq",
        "2:",
        kcs = in(reg) KERNEL_CS as u64,
        tmp = lateout(reg) _,
    );

    // تحميل بقية الـ segment registers
    core::arch::asm!(
        "mov ds, {0:x}",
        "mov es, {0:x}",
        "mov ss, {0:x}",
        in(reg) KERNEL_DS,
        options(nostack, preserves_flags)
    );

    // تحميل GS/FS بصفر (per-CPU يُعد لاحقاً عبر MSR)
    core::arch::asm!(
        "mov fs, {0:x}",
        "mov gs, {0:x}",
        in(reg) 0u16,
        options(nostack, preserves_flags)
    );

    // تحميل TSS
    core::arch::asm!(
        "ltr {0:x}",
        in(reg) TSS_SEL,
        options(nostack, preserves_flags)
    );
}

/// ⑤ تهيئة GDT + TSS لـ AP بذاكرة مستقلة تماماً
/// يُستدعى بدل `init(0)` على الأنوية الثانوية — تحميل TSS مشارك يُسبب #GP!
pub unsafe fn init_ap(cpu_id: usize, kernel_stack: u64) {
    if cpu_id >= MAX_CPUS { return; }

    let tss_per_cpu = &mut *TSS_PER_CPU.get();
    let ap_ist = &*AP_IST_STACKS.get();

    // تحديث rsp0 لـ AP TSS
    tss_per_cpu[cpu_id].0.rsp0_low  = kernel_stack as u32;
    tss_per_cpu[cpu_id].0.rsp0_high = (kernel_stack >> 32) as u32;
    tss_per_cpu[cpu_id].0.iopb_offset = size_of::<Tss>() as u16;

    // ⑰ P17-fix: تهيئة مكدسات IST الخاصة بكل AP — تُمنع Triple Fault عند Double Fault
    // كل AP له مكدس DF/NMI/MC منفصل في AP_IST_STACKS[cpu_id]
    // الحساب: أعلى المكدس (stack grows downward) = base + 8192
    let df_top  = ap_ist[cpu_id].df_stack.as_ptr().add(8192) as u64;
    let nmi_top = ap_ist[cpu_id].nmi_stack.as_ptr().add(8192) as u64;
    let mc_top  = ap_ist[cpu_id].mc_stack.as_ptr().add(8192) as u64;
    tss_per_cpu[cpu_id].0.ist1_low  = df_top  as u32;
    tss_per_cpu[cpu_id].0.ist1_high = (df_top  >> 32) as u32; // IST1 = #DF
    tss_per_cpu[cpu_id].0.ist2_low  = nmi_top as u32;
    tss_per_cpu[cpu_id].0.ist2_high = (nmi_top >> 32) as u32; // IST2 = NMI
    tss_per_cpu[cpu_id].0.ist3_low  = mc_top  as u32;
    tss_per_cpu[cpu_id].0.ist3_high = (mc_top  >> 32) as u32; // IST3 = #MC

    let tss_addr = &tss_per_cpu[cpu_id].0 as *const Tss as u64;
    let tss_size = (size_of::<Tss>() - 1) as u64;

    // بناء GDT خاص بـ AP
    let gdt = &mut (*GDT_PER_CPU.get())[cpu_id];
    gdt[0] = 0;
    gdt[1] = 0x00AF_9A00_0000_FFFF;
    gdt[2] = 0x00CF_9200_0000_FFFF;
    gdt[3] = 0x00CF_F200_0000_FFFF;
    gdt[4] = 0x00AF_FA00_0000_FFFF;
    let tss_low: u64 =
        (tss_size & 0xFFFF)
        | ((tss_addr & 0xFFFF) << 16)
        | (((tss_addr >> 16) & 0xFF) << 32)
        | (0x89u64 << 40)
        | (((tss_size >> 16) & 0xF) << 48)
        | (((tss_addr >> 24) & 0xFF) << 56);
    gdt[5] = tss_low;
    gdt[6] = tss_addr >> 32;

    let gdt_ptr = GdtPointer { limit: (7 * 8 - 1) as u16, base: gdt.as_ptr() as u64 };

    core::arch::asm!("lgdt [{}]", in(reg) &gdt_ptr, options(readonly, nostack, preserves_flags));

    // إعادة تحميل CS
    core::arch::asm!(
        "push {kcs}", "lea {tmp}, [rip + 2f]", "push {tmp}", "retfq", "2:",
        kcs = in(reg) KERNEL_CS as u64, tmp = lateout(reg) _,
    );

    core::arch::asm!(
        "mov ds, {0:x}", "mov es, {0:x}", "mov ss, {0:x}",
        in(reg) KERNEL_DS, options(nostack, preserves_flags)
    );

    // P179-fix: تصفير مسجلي FS و GS (Selector + Hidden Descriptor Cache).
    // في BSP يتم ذلك في init()؛ لكن init_ap() كانت تتركهما يحملان
    // بيانات عشوائية من Real Mode / BIOS تُسبب #GP(0) على AMD EPYC وKVM.
    // يجب التصفير قبل كتابة MSR_GS_BASE لضمان حالة 64-bit Long Mode نظيفة.
    core::arch::asm!(
        "mov fs, {0:x}",
        "mov gs, {0:x}",
        in(reg) 0u16,
        options(nostack, preserves_flags)
    );

    // ⑤ تحميل TSS الخاص بـ AP — لا يُعيد كتابة TSS BSP
    core::arch::asm!("ltr {0:x}", in(reg) TSS_SEL, options(nostack, preserves_flags));
}
