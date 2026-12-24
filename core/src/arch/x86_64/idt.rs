// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! IDT — Interrupt Descriptor Table لـ x86_64
//!
//! يحتوي كل معالجات الأخطاء (exceptions) ومعالج التايمر (IRQ0).
//! كل الكود هنا خاص بـ x86_64 — لا يُستدعى مباشرة من بقية النواة.
//!
//! الواجهة الوحيدة: `init()` يُستدعى عبر `interrupts::init()`.

use crate::hal::{TextOutput, Color};
use crate::platform::EarlyConsole as VgaTextOutput;

/// Vector numbers بعد PIC remap
const TIMER_VECTOR:    usize = 0x20; // IRQ0
const KEYBOARD_VECTOR: usize = 0x21; // IRQ1

/// عنوان افتراضي محلي لإطار المقاطعة العتادي (صفر تبعيات خارجية)
#[repr(transparent)]
#[derive(Clone, Copy)]
struct VirtAddr(u64);

impl VirtAddr {
    #[inline(always)]
    const fn as_u64(self) -> u64 { self.0 }
}

/// واصف مقطع 16-بت مطابق لـ CS/SS في إطار المقاطعة العتادي
#[repr(transparent)]
#[derive(Clone, Copy)]
struct SegmentSelector(u16);

/// مسجّل الأعلام 64-بت في إطار المقاطعة العتادي
#[repr(transparent)]
#[derive(Clone, Copy)]
struct RFlags(u64);

impl RFlags {
    #[inline(always)]
    const fn bits(self) -> u64 { self.0 }
}

/// إطار المكدس الذي يدفعه المعالج تلقائياً عند دخول المقاطعة أو الاستثناء (40 بايت)
#[repr(C)]
#[derive(Clone, Copy)]
struct InterruptStackFrame {
    instruction_pointer: VirtAddr,
    code_segment:        SegmentSelector,
    _reserved1:          [u8; 6],
    cpu_flags:           RFlags,
    stack_pointer:       VirtAddr,
    stack_segment:       SegmentSelector,
    _reserved2:          [u8; 6],
}

/// بتات رمز الخطأ في استثناء #PF (Intel Vol. 3A §4.7)
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct PageFaultErrorCode(u64);

impl PageFaultErrorCode {
    const PROTECTION_VIOLATION: Self = Self(1 << 0);
    const CAUSED_BY_WRITE:      Self = Self(1 << 1);

    #[inline(always)]
    const fn bits(self) -> u64 { self.0 }

    #[inline(always)]
    const fn contains(self, flag: Self) -> bool { (self.0 & flag.0) == flag.0 }
}

/// مدخل بوابة 64-بت واحد في جدول IDT (16 بايت)
#[repr(C)]
#[derive(Clone, Copy)]
struct IdtEntry {
    offset_low: u16,
    selector:   u16,
    ist:        u8,
    type_attr:  u8,
    offset_mid: u16,
    offset_hi:  u32,
    reserved:   u32,
}

impl IdtEntry {
    const fn missing() -> Self {
        Self {
            offset_low: 0,
            selector:   0,
            ist:        0,
            type_attr:  0,
            offset_mid: 0,
            offset_hi:  0,
            reserved:   0,
        }
    }

    /// بوابة مقاطعة 64-بت: Present=1 (bit 7), DPL=0, Type=0xE Interrupt Gate (تعطّل IF تلقائياً)
    #[inline]
    fn set_handler_addr(&mut self, addr: u64) -> &mut Self {
        self.offset_low = addr as u16;
        self.selector   = super::gdt::KERNEL_CS;
        self.ist        = 0;
        self.type_attr  = 0x8E;
        self.offset_mid = (addr >> 16) as u16;
        self.offset_hi  = (addr >> 32) as u32;
        self.reserved   = 0;
        self
    }

    /// ربط البوابة بمكدس طوارئ IST (0-indexed: 0→IST1 .. 6→IST7 في TSS)
    #[inline]
    fn set_stack_index(&mut self, index: u8) -> &mut Self {
        assert!(index < 7, "IDT IST index out of range 0..7");
        self.ist = index + 1;
        self
    }
}

#[repr(C, align(16))]
struct IdtTable([IdtEntry; 256]);

impl IdtTable {
    const fn empty() -> Self {
        Self([IdtEntry::missing(); 256])
    }

    #[inline]
    fn set_vec(&mut self, vec: usize, addr: u64) -> &mut IdtEntry {
        self.0[vec].set_handler_addr(addr)
    }

    #[inline]
    fn load(&self) {
        #[repr(C, packed)]
        struct IdtDescriptor {
            limit: u16,
            base:  u64,
        }
        let desc = IdtDescriptor {
            limit: (core::mem::size_of::<Self>() - 1) as u16,
            base:  self.0.as_ptr() as u64,
        };
        // Safety: جدول IDT ثابت العمر في قطاع البيانات الساكن ومملوء بالكامل قبل الاستدعاء.
        unsafe {
            core::arch::asm!(
                "lidt [{}]",
                in(reg) &desc,
                options(readonly, nostack, preserves_flags)
            );
        }
    }
}

const _: () = {
    assert!(core::mem::size_of::<InterruptStackFrame>() == 40);
    assert!(core::mem::size_of::<IdtEntry>() == 16);
    assert!(core::mem::size_of::<IdtTable>() == 4096);
};

static IDT: crate::sync::SyncCell<IdtTable> = crate::sync::SyncCell::new(IdtTable::empty());
static IDT_READY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static IDT_INIT_LOCK: crate::sync::SpinlockIrq<()> = crate::sync::SpinlockIrq::new(());

fn populate_idt(idt: &mut IdtTable) {
    // ── استثناءات المعالج (Vectors 0..19) ─────────────────────────────
    idt.set_vec(0,  divide_error_entry_asm        as *const () as u64); // #DE
    idt.set_vec(1,  debug_entry_asm               as *const () as u64); // #DB — P206-fix
    idt.set_vec(2,  nmi_entry_asm                 as *const () as u64)
        .set_stack_index(1);                                            // IST2 = NMI
    idt.set_vec(3,  breakpoint_entry_asm          as *const () as u64); // #BP
    idt.set_vec(4,  overflow_entry_asm            as *const () as u64); // #OF
    idt.set_vec(5,  bound_range_entry_asm         as *const () as u64); // #BR
    idt.set_vec(6,  invalid_opcode_entry_asm      as *const () as u64); // #UD
    idt.set_vec(7,  device_not_avail_entry_asm    as *const () as u64); // #NM
    idt.set_vec(8,  double_fault_entry_asm        as *const () as u64)
        .set_stack_index(0);                                            // IST1 = #DF
    idt.set_vec(10, invalid_tss_entry_asm         as *const () as u64); // #TS — P206-fix
    idt.set_vec(11, segment_not_present_entry_asm as *const () as u64); // #NP — P206-fix
    idt.set_vec(12, stack_segment_entry_asm       as *const () as u64); // #SS — P206-fix
    idt.set_vec(13, gpf_entry_asm                 as *const () as u64); // #GP
    idt.set_vec(14, page_fault_entry_asm          as *const () as u64); // #PF
    idt.set_vec(16, x87_fp_entry_asm              as *const () as u64); // #MF
    idt.set_vec(17, alignment_check_entry_asm     as *const () as u64); // #AC — P206-fix
    // P184-fix: تسجيل معالج Machine Check (#MC, Vector 18) على IST3 (MC_STACK).
    idt.set_vec(18, machine_check_entry_asm       as *const () as u64)
        .set_stack_index(2);                                            // IST3 = MC_STACK
    idt.set_vec(19, simd_fp_entry_asm             as *const () as u64); // #XM

    // ── Timer IRQ0 (Vector 0x20) ──────────────────────────────────────
    idt.set_vec(TIMER_VECTOR, timer_entry_asm as *const () as u64);

    // ── ⑤ IRQ1-15 (Vectors 0x21..0x2F) ───────────────────────────────
    let irq_handlers: [unsafe extern "C" fn(); 15] = [
        irq1_entry,  irq2_entry,  irq3_entry,  irq4_entry,  irq5_entry,
        irq6_entry,  irq7_entry,  irq8_entry,  irq9_entry,  irq10_entry,
        irq11_entry, irq12_entry, irq13_entry, irq14_entry, irq15_entry,
    ];
    for (i, handler) in irq_handlers.iter().enumerate() {
        idt.set_vec(KEYBOARD_VECTOR + i, *handler as *const () as u64);
    }

    // ── ⑰ MSI vectors 0x30..0x3F — NVMe و PCI MSI-X ────────────────
    let msi_handlers: [unsafe extern "C" fn(); 16] = [
        msi0_entry,  msi1_entry,  msi2_entry,  msi3_entry,
        msi4_entry,  msi5_entry,  msi6_entry,  msi7_entry,
        msi8_entry,  msi9_entry,  msi10_entry, msi11_entry,
        msi12_entry, msi13_entry, msi14_entry, msi15_entry,
    ];
    for (i, handler) in msi_handlers.iter().enumerate() {
        idt.set_vec(0x30 + i, *handler as *const () as u64);
    }

    // ── ⑯ IPI + Spurious APIC Vector ─────────────────────────────────
    idt.set_vec(0xFD, ipi_tlb_entry              as *const () as u64);
    idt.set_vec(0xFE, ipi_sched_entry            as *const () as u64);
    // P77-fix: معالج المقاطعات الكاذبة (Spurious Interrupt Vector 0xFF — بلا EOI)
    idt.set_vec(0xFF, spurious_interrupt_entry_asm as *const () as u64);
}

pub fn init() {
    let _guard = IDT_INIT_LOCK.lock();
    if !IDT_READY.load(core::sync::atomic::Ordering::Acquire) {
        // Safety: تحت IDT_INIT_LOCK وIDT_READY=false — تهيئة وحيدة لمرة واحدة على BSP.
        let idt = unsafe { IDT.get_mut() };
        populate_idt(idt);
        IDT_READY.store(true, core::sync::atomic::Ordering::Release);
    }
    // Safety: جدول IDT مملوء وثابت العمر.
    unsafe { IDT.as_ref().load(); }
}

/// إعادة تحميل IDT على core جديد (AP) — ⑯ SMP
/// يستخدم نفس IDT static المشترك.
pub fn reload() {
    if IDT_READY.load(core::sync::atomic::Ordering::Acquire) {
        // Safety: قراءة فقط بعد Release من init().
        unsafe { IDT.as_ref().load(); }
    }
}

// ── معالجات الأخطاء (Naked Entry Stubs + Aligned SysV C Inner Handlers) ────
//
// ملاحظة معمارية مهمة (Stack Alignment + XMM Preservation):
// على x86-64 تدخل المقاطعات/الاستثناءات بدون رمز خطأ مع RSP % 16 == 8 (40B frame)،
// ومع رمز خطأ مع RSP % 16 == 0 (48B frame).
// عيّن extern "x86-interrupt" في LLVM على هدف x86_64-unknown-none كان يُولد أحياناً
// إطاراً بمحاذاة RSP % 16 == 8 قبل استدعاء الدوال الفرعية، مما يُفجّر movdqa (#GP)
// داخل reap_pending_dead() عند قتل مهمة Ring 3 عبر #PF.
// استخدام بوابات #[unsafe(naked)] يضمن محاذاة RSP % 16 == 0 تماماً قبل كل call
// ويحفظ xmm0..xmm15 للمعالجات القابلة للاستئناف (#PF / #BP / NMI).

macro_rules! make_exc_noerr_stub {
    ($entry:ident, $inner:ident) => {
        #[unsafe(naked)]
        unsafe extern "C" fn $entry() {
            core::arch::naked_asm!(
                "cld",
                "push r12",
                "push rax", "push rcx", "push rdx",
                "push rsi", "push rdi",
                "push r8",  "push r9",  "push r10", "push r11",
                // CS عند [rsp + 88] (80B saved + 8B RIP)
                "mov rax, [rsp + 88]",
                "and rax, 3",
                "mov r12d, eax",
                "jz 42f",
                "swapgs",
                "42:",
                "lea rdi, [rsp + 80]",
                // 40B frame + 80B pushes = 120B (RSP % 16 == 8) -> sub 8 للمحاذاة 16B
                "sub rsp, 8",
                "call {inner}",
                "add rsp, 8",
                "test r12d, r12d",
                "jz 43f",
                "swapgs",
                "43:",
                "pop r11", "pop r10", "pop r9",  "pop r8",
                "pop rdi", "pop rsi", "pop rdx", "pop rcx", "pop rax",
                "pop r12",
                "iretq",
                inner = sym $inner,
            );
        }
    };
}

macro_rules! make_exc_err_stub {
    ($entry:ident, $inner:ident) => {
        #[unsafe(naked)]
        unsafe extern "C" fn $entry() {
            core::arch::naked_asm!(
                "cld",
                "push r12",
                "push rax", "push rcx", "push rdx",
                "push rsi", "push rdi",
                "push r8",  "push r9",  "push r10", "push r11",
                // 48B frame (RSP % 16 == 0) + 80B pushes = 128B (RSP % 16 == 0)
                // [rsp + 80] = ErrorCode, [rsp + 88] = RIP, [rsp + 96] = CS
                "mov rax, [rsp + 96]",
                "and rax, 3",
                "mov r12d, eax",
                "jz 42f",
                "swapgs",
                "42:",
                "lea rdi, [rsp + 88]",
                "mov rsi, [rsp + 80]",
                "call {inner}",
                "test r12d, r12d",
                "jz 43f",
                "swapgs",
                "43:",
                "pop r11", "pop r10", "pop r9",  "pop r8",
                "pop rdi", "pop rsi", "pop rdx", "pop rcx", "pop rax",
                "pop r12",
                "add rsp, 8", // تجاوز ErrorCode قبل iretq
                "iretq",
                inner = sym $inner,
            );
        }
    };
}

#[unsafe(naked)]
unsafe extern "C" fn breakpoint_entry_asm() {
    core::arch::naked_asm!(
        "cld",
        "push r12",
        "push rax", "push rcx", "push rdx",
        "push rsi", "push rdi",
        "push r8",  "push r9",  "push r10", "push r11",
        "mov rax, [rsp + 88]",
        "and rax, 3",
        "mov r12d, eax",
        "jz 42f",
        "swapgs",
        "42:",
        "lea rdi, [rsp + 80]",
        // 40B + 80B + 264B (8B align + 256B XMM0..15) = 384B (RSP % 16 == 0)
        "sub rsp, 264",
        "movdqa [rsp + 0x00], xmm0",
        "movdqa [rsp + 0x10], xmm1",
        "movdqa [rsp + 0x20], xmm2",
        "movdqa [rsp + 0x30], xmm3",
        "movdqa [rsp + 0x40], xmm4",
        "movdqa [rsp + 0x50], xmm5",
        "movdqa [rsp + 0x60], xmm6",
        "movdqa [rsp + 0x70], xmm7",
        "movdqa [rsp + 0x80], xmm8",
        "movdqa [rsp + 0x90], xmm9",
        "movdqa [rsp + 0xA0], xmm10",
        "movdqa [rsp + 0xB0], xmm11",
        "movdqa [rsp + 0xC0], xmm12",
        "movdqa [rsp + 0xD0], xmm13",
        "movdqa [rsp + 0xE0], xmm14",
        "movdqa [rsp + 0xF0], xmm15",
        "call {inner}",
        "movdqa xmm0,  [rsp + 0x00]",
        "movdqa xmm1,  [rsp + 0x10]",
        "movdqa xmm2,  [rsp + 0x20]",
        "movdqa xmm3,  [rsp + 0x30]",
        "movdqa xmm4,  [rsp + 0x40]",
        "movdqa xmm5,  [rsp + 0x50]",
        "movdqa xmm6,  [rsp + 0x60]",
        "movdqa xmm7,  [rsp + 0x70]",
        "movdqa xmm8,  [rsp + 0x80]",
        "movdqa xmm9,  [rsp + 0x90]",
        "movdqa xmm10, [rsp + 0xA0]",
        "movdqa xmm11, [rsp + 0xB0]",
        "movdqa xmm12, [rsp + 0xC0]",
        "movdqa xmm13, [rsp + 0xD0]",
        "movdqa xmm14, [rsp + 0xE0]",
        "movdqa xmm15, [rsp + 0xF0]",
        "add rsp, 264",
        "test r12d, r12d",
        "jz 43f",
        "swapgs",
        "43:",
        "pop r11", "pop r10", "pop r9",  "pop r8",
        "pop rdi", "pop rsi", "pop rdx", "pop rcx", "pop rax",
        "pop r12",
        "iretq",
        inner = sym breakpoint_inner,
    );
}

extern "C" fn breakpoint_inner(_stack_frame: &InterruptStackFrame) {
    let mut out = VgaTextOutput;
    out.write_colored("\n[EXCEPTION: BREAKPOINT]\n", Color::White, Color::Red);
}

// ── NMI handler (IST2) — Paranoid swapgs ─────────────────────────────
//
// المشكلة: NMI يمكن أن يقع في إحدى حالتين:
//   A) في user mode (CS.RPL=3)  → GS = user GS → نحتاج swapgs
//   B) في kernel mode (CS.RPL=0) → GS = kernel GS بالعادة
//
// النافذة الحرجة (B-unsafe): بين تعليمة `syscall` وأول `swapgs`
//   في هذه النافذة: CS=kernel لكن GS=user — swapgs مرة واحدة يُفسد الحالة
//
// IST2 يضمن مكدس نظيف في جميع الحالات (لا race مع مكدس سياق البرنامج)

#[unsafe(naked)]
unsafe extern "C" fn nmi_entry_asm() {
    core::arch::naked_asm!(
        "cld",
        "push r12",
        "push rax", "push rcx", "push rdx",
        "push rsi", "push rdi",
        "push r8",  "push r9",  "push r10", "push r11",
        "lea rdi, [rsp + 80]",
        // 40B + 80B + 264B (8B align + 256B XMM0..15) = 384B (RSP % 16 == 0)
        "sub rsp, 264",
        "movdqa [rsp + 0x00], xmm0",
        "movdqa [rsp + 0x10], xmm1",
        "movdqa [rsp + 0x20], xmm2",
        "movdqa [rsp + 0x30], xmm3",
        "movdqa [rsp + 0x40], xmm4",
        "movdqa [rsp + 0x50], xmm5",
        "movdqa [rsp + 0x60], xmm6",
        "movdqa [rsp + 0x70], xmm7",
        "movdqa [rsp + 0x80], xmm8",
        "movdqa [rsp + 0x90], xmm9",
        "movdqa [rsp + 0xA0], xmm10",
        "movdqa [rsp + 0xB0], xmm11",
        "movdqa [rsp + 0xC0], xmm12",
        "movdqa [rsp + 0xD0], xmm13",
        "movdqa [rsp + 0xE0], xmm14",
        "movdqa [rsp + 0xF0], xmm15",
        "call {inner}",
        "movdqa xmm0,  [rsp + 0x00]",
        "movdqa xmm1,  [rsp + 0x10]",
        "movdqa xmm2,  [rsp + 0x20]",
        "movdqa xmm3,  [rsp + 0x30]",
        "movdqa xmm4,  [rsp + 0x40]",
        "movdqa xmm5,  [rsp + 0x50]",
        "movdqa xmm6,  [rsp + 0x60]",
        "movdqa xmm7,  [rsp + 0x70]",
        "movdqa xmm8,  [rsp + 0x80]",
        "movdqa xmm9,  [rsp + 0x90]",
        "movdqa xmm10, [rsp + 0xA0]",
        "movdqa xmm11, [rsp + 0xB0]",
        "movdqa xmm12, [rsp + 0xC0]",
        "movdqa xmm13, [rsp + 0xD0]",
        "movdqa xmm14, [rsp + 0xE0]",
        "movdqa xmm15, [rsp + 0xF0]",
        "add rsp, 264",
        "pop r11", "pop r10", "pop r9",  "pop r8",
        "pop rdi", "pop rsi", "pop rdx", "pop rcx", "pop rax",
        "pop r12",
        "iretq",
        inner = sym nmi_inner,
    );
}

extern "C" fn nmi_inner(sf: &InterruptStackFrame) {
    // Req #25: NMI Watchdog check (Hard-Lockup detection)
    {
        let cpu_id = unsafe { crate::platform::pc::apic::current_cpu_id() } as usize;
        let rip = sf.instruction_pointer.as_u64();
        crate::platform::pc::apic::nmi_watchdog_check(cpu_id, rip);
    }
    // P97-fix / P174-fix / P196-fix / P201-fix: Paranoid NMI Entry
    unsafe extern "C" {
        static sysret_window_begin: u8;
        static sysret_window_end: u8;
        static trampoline_window_begin: u8;
        static trampoline_window_end: u8;
        static syscall_swapgs_window_begin: u8;
        static syscall_swapgs_window_end: u8;
    }
    let nmi_rip = sf.instruction_pointer.as_u64();
    let win_begin  = &raw const sysret_window_begin    as u64;
    let win_end    = &raw const sysret_window_end      as u64;
    let tramp_begin = &raw const trampoline_window_begin as u64;
    let tramp_end   = &raw const trampoline_window_end   as u64;
    let swapgs_begin = &raw const syscall_swapgs_window_begin as u64;
    let swapgs_end   = &raw const syscall_swapgs_window_end   as u64;
    let in_sysret_window     = nmi_rip >= win_begin    && nmi_rip < win_end;
    let in_trampoline_window = nmi_rip >= tramp_begin  && nmi_rip < tramp_end;
    let in_swapgs_window     = nmi_rip >= swapgs_begin && nmi_rip < swapgs_end;

    let came_from_userspace = (sf.code_segment.0 & 0x3) != 0;
    let need_swapgs = came_from_userspace || in_sysret_window || in_trampoline_window || in_swapgs_window;

    if need_swapgs {
        // SAFETY: Paranoid check detected GS holds user base on entry.
        unsafe { core::arch::asm!("swapgs", options(nostack, preserves_flags)); }
    }

    if need_swapgs {
        // SAFETY: Restore previous GS base prior to NMI return.
        unsafe { core::arch::asm!("swapgs", options(nostack, preserves_flags)); }
    }
}

#[unsafe(naked)]
unsafe extern "C" fn double_fault_entry_asm() {
    core::arch::naked_asm!(
        "cld",
        "push r12",
        "push rax", "push rcx", "push rdx",
        "push rsi", "push rdi",
        "push r8",  "push r9",  "push r10", "push r11",
        "lea rdi, [rsp + 88]",
        "mov rsi, [rsp + 80]",
        "call {inner}",
        "pop r11", "pop r10", "pop r9",  "pop r8",
        "pop rdi", "pop rsi", "pop rdx", "pop rcx", "pop rax",
        "pop r12",
        "add rsp, 8",
        "iretq",
        inner = sym double_fault_inner,
    );
}

extern "C" fn double_fault_inner(stack_frame: &InterruptStackFrame, error_code: u64) -> ! {
    let cr2 = unsafe { crate::arch::fault_addr() };
    let cr3 = crate::mm::vmm::current_root();
    crate::serial_log!(
        "\n[EXCEPTION: DOUBLE FAULT] err={:#x} RIP={:#x} CS={:#x} RSP={:#x} RFLAGS={:#x} CR2={:#x} CR3={:#x}\n",
        error_code,
        stack_frame.instruction_pointer.as_u64(),
        stack_frame.code_segment.0,
        stack_frame.stack_pointer.as_u64(),
        stack_frame.cpu_flags.bits(),
        cr2,
        cr3
    );
    loop { unsafe { crate::arch::halt(); } }
}

// ── P184-fix: Machine Check Exception (#MC — Vector 18) ─────────────────
#[unsafe(naked)]
unsafe extern "C" fn machine_check_entry_asm() {
    core::arch::naked_asm!(
        "cld",
        "push r12",
        "push rax", "push rcx", "push rdx",
        "push rsi", "push rdi",
        "push r8",  "push r9",  "push r10", "push r11",
        "lea rdi, [rsp + 80]",
        "sub rsp, 8",
        "call {inner}",
        "add rsp, 8",
        "pop r11", "pop r10", "pop r9",  "pop r8",
        "pop rdi", "pop rsi", "pop rdx", "pop rcx", "pop rax",
        "pop r12",
        "iretq",
        inner = sym machine_check_inner,
    );
}

extern "C" fn machine_check_inner(_stack_frame: &InterruptStackFrame) -> ! {
    // قراءة IA32_MCG_STATUS (MSR 0x17A)
    let mcg_status: u64;
    unsafe {
        let lo: u32;
        let hi: u32;
        core::arch::asm!(
            "rdmsr",
            in("ecx") 0x17Au32,
            out("eax") lo,
            out("edx") hi,
            options(nostack, preserves_flags)
        );
        mcg_status = ((hi as u64) << 32) | (lo as u64);
    }
    crate::serial_log!(
        "[PANIC] Machine Check Exception! IA32_MCG_STATUS=0x{:016x} — Hardware fault (ECC/Cache/Bus). System halted.",
        mcg_status
    );
    loop { unsafe { crate::arch::halt(); } }
}

// ── P65-fix: معالجات الاستثناءات المعمارية الغائبة ─────────────────────
//
// swapgs يُنفّذ مرة واحدة عند مدخل الـ naked stub إذا CS.RPL == 3 (ومعكوسه عند العودة)،
// ولا يُعاد استدعاؤه قبل exit_current_task / yield_now (P150/P151-fix).

/// دالة مساعدة موحّدة: تُنهي المهمة الحالية إذا كان الخطأ من Ring 3
/// وإلا تُجمّد النواة (خطأ في kernel → لا حل آمن)
#[inline(always)]
fn kill_or_panic(sf: &InterruptStackFrame, name: &str) {
    let from_user = sf.code_segment.0 & 3 == 3;
    if from_user {
        let mut out = VgaTextOutput;
        out.write_colored("\n[EXC] ring3 fault: ", Color::Yellow, Color::Black);
        out.write_colored(name, Color::Yellow, Color::Black);
        out.write_colored(" — killing task\n", Color::Yellow, Color::Black);
        let cur_slot = crate::sched::current_slot();
        if crate::ipc::snapshot::has_active_snapshot(cur_slot) {
            let _ = crate::ipc::snapshot::rollback_task_to_snapshot(cur_slot);
            crate::sched::yield_now();
        } else {
            crate::sched::exit_current_task();
            crate::sched::yield_now();
        }
    } else {
        let mut out = VgaTextOutput;
        out.write_colored("\n[EXC] kernel fault: ", Color::White, Color::Red);
        out.write_colored(name, Color::White, Color::Red);
        out.write_colored("\n", Color::White, Color::Red);
        loop { unsafe { crate::arch::halt(); } }
    }
}

make_exc_noerr_stub!(divide_error_entry_asm, divide_error_inner);
extern "C" fn divide_error_inner(sf: &InterruptStackFrame) {
    kill_or_panic(sf, "#DE divide-by-zero");
}

make_exc_noerr_stub!(overflow_entry_asm, overflow_inner);
extern "C" fn overflow_inner(sf: &InterruptStackFrame) {
    kill_or_panic(sf, "#OF overflow");
}

make_exc_noerr_stub!(bound_range_entry_asm, bound_range_inner);
extern "C" fn bound_range_inner(sf: &InterruptStackFrame) {
    kill_or_panic(sf, "#BR bound-range");
}

make_exc_noerr_stub!(invalid_opcode_entry_asm, invalid_opcode_inner);
extern "C" fn invalid_opcode_inner(sf: &InterruptStackFrame) {
    kill_or_panic(sf, "#UD invalid opcode");
}

make_exc_noerr_stub!(device_not_avail_entry_asm, device_not_avail_inner);
extern "C" fn device_not_avail_inner(sf: &InterruptStackFrame) {
    kill_or_panic(sf, "#NM device not available");
}

make_exc_noerr_stub!(x87_fp_entry_asm, x87_fp_inner);
extern "C" fn x87_fp_inner(sf: &InterruptStackFrame) {
    kill_or_panic(sf, "#MF x87 FP error");
}

make_exc_noerr_stub!(simd_fp_entry_asm, simd_fp_inner);
extern "C" fn simd_fp_inner(sf: &InterruptStackFrame) {
    kill_or_panic(sf, "#XM SIMD FP exception");
}

// ── P206-fix: معالجات الاستثناءات المعمارية الغائبة ─────────────────────────

make_exc_noerr_stub!(debug_entry_asm, debug_inner);
extern "C" fn debug_inner(sf: &InterruptStackFrame) {
    kill_or_panic(sf, "#DB debug exception");
}

make_exc_err_stub!(invalid_tss_entry_asm, invalid_tss_inner);
extern "C" fn invalid_tss_inner(sf: &InterruptStackFrame, _error_code: u64) {
    kill_or_panic(sf, "#TS invalid TSS");
}

make_exc_err_stub!(segment_not_present_entry_asm, segment_not_present_inner);
extern "C" fn segment_not_present_inner(sf: &InterruptStackFrame, _error_code: u64) {
    kill_or_panic(sf, "#NP segment not present");
}

make_exc_err_stub!(stack_segment_entry_asm, stack_segment_inner);
extern "C" fn stack_segment_inner(sf: &InterruptStackFrame, _error_code: u64) {
    kill_or_panic(sf, "#SS stack-segment fault");
}

make_exc_err_stub!(alignment_check_entry_asm, alignment_check_inner);
extern "C" fn alignment_check_inner(sf: &InterruptStackFrame, _error_code: u64) {
    kill_or_panic(sf, "#AC alignment check");
}

// P77-fix: معالج المقاطعات الكاذبة (Spurious Interrupt — Vector 0xFF)
#[unsafe(naked)]
unsafe extern "C" fn spurious_interrupt_entry_asm() {
    core::arch::naked_asm!("iretq");
}

make_exc_err_stub!(gpf_entry_asm, gpf_inner);
extern "C" fn gpf_inner(stack_frame: &InterruptStackFrame, error_code: u64) {
    let from_user = stack_frame.code_segment.0 & 3 == 3;

    let mut out = VgaTextOutput;
    out.write_colored("\n[GPF] err=", Color::White, Color::Red);
    write_hex(&mut out, error_code);
    out.write_colored(" RIP=", Color::White, Color::Red);
    write_hex(&mut out, stack_frame.instruction_pointer.as_u64());
    out.write_colored(" CS=", Color::White, Color::Red);
    write_hex(&mut out, stack_frame.code_segment.0 as u64);
    out.write_colored("\n", Color::White, Color::Black);

    if from_user {
        out.write_colored("[GPF] ring3 fault — killing task\n", Color::Yellow, Color::Black);
        crate::sched::exit_current_task();
        crate::sched::yield_now();
    }
    // SAFETY: Ring 0 halt loop on unrecoverable fault.
    loop { unsafe { crate::arch::halt(); } }
}

fn write_hex(out: &mut VgaTextOutput, val: u64) {
    use crate::hal::TextOutput;
    let hex = b"0123456789ABCDEF";
    let mut buf = [0u8; 18]; // "0x" + 16 hex digits
    buf[0] = b'0'; buf[1] = b'x';
    for i in 0..16 {
        buf[2 + i] = hex[((val >> (60 - i * 4)) & 0xF) as usize];
    }
    out.write_str(unsafe { core::str::from_utf8_unchecked(&buf) });
}

#[unsafe(naked)]
unsafe extern "C" fn page_fault_entry_asm() {
    core::arch::naked_asm!(
        "cld",
        "push r12",
        "push rax", "push rcx", "push rdx",
        "push rsi", "push rdi",
        "push r8",  "push r9",  "push r10", "push r11",
        // 48B frame (RSP % 16 == 0) + 80B pushes = 128B (RSP % 16 == 0)
        // [rsp + 80] = ErrorCode, [rsp + 88] = RIP, [rsp + 96] = CS
        "mov rax, [rsp + 96]",
        "and rax, 3",
        "mov r12d, eax",
        "jz 42f",
        "swapgs",
        "42:",
        "lea rdi, [rsp + 88]",
        "mov rsi, [rsp + 80]",
        // 256B = 16 * 16B لحفظ xmm0..xmm15 مع بقاء RSP % 16 == 0 قبل call
        "sub rsp, 256",
        "movdqa [rsp + 0x00], xmm0",
        "movdqa [rsp + 0x10], xmm1",
        "movdqa [rsp + 0x20], xmm2",
        "movdqa [rsp + 0x30], xmm3",
        "movdqa [rsp + 0x40], xmm4",
        "movdqa [rsp + 0x50], xmm5",
        "movdqa [rsp + 0x60], xmm6",
        "movdqa [rsp + 0x70], xmm7",
        "movdqa [rsp + 0x80], xmm8",
        "movdqa [rsp + 0x90], xmm9",
        "movdqa [rsp + 0xA0], xmm10",
        "movdqa [rsp + 0xB0], xmm11",
        "movdqa [rsp + 0xC0], xmm12",
        "movdqa [rsp + 0xD0], xmm13",
        "movdqa [rsp + 0xE0], xmm14",
        "movdqa [rsp + 0xF0], xmm15",
        "call {inner}",
        "movdqa xmm0,  [rsp + 0x00]",
        "movdqa xmm1,  [rsp + 0x10]",
        "movdqa xmm2,  [rsp + 0x20]",
        "movdqa xmm3,  [rsp + 0x30]",
        "movdqa xmm4,  [rsp + 0x40]",
        "movdqa xmm5,  [rsp + 0x50]",
        "movdqa xmm6,  [rsp + 0x60]",
        "movdqa xmm7,  [rsp + 0x70]",
        "movdqa xmm8,  [rsp + 0x80]",
        "movdqa xmm9,  [rsp + 0x90]",
        "movdqa xmm10, [rsp + 0xA0]",
        "movdqa xmm11, [rsp + 0xB0]",
        "movdqa xmm12, [rsp + 0xC0]",
        "movdqa xmm13, [rsp + 0xD0]",
        "movdqa xmm14, [rsp + 0xE0]",
        "movdqa xmm15, [rsp + 0xF0]",
        "add rsp, 256",
        "test r12d, r12d",
        "jz 43f",
        "swapgs",
        "43:",
        "pop r11", "pop r10", "pop r9",  "pop r8",
        "pop rdi", "pop rsi", "pop rdx", "pop rcx", "pop rax",
        "pop r12",
        "add rsp, 8",
        "iretq",
        inner = sym page_fault_inner,
    );
}

extern "C" fn page_fault_inner(stack_frame: &InterruptStackFrame, error_code_raw: u64) {
    let error_code = PageFaultErrorCode(error_code_raw);
    let cr2: u64;
    unsafe { cr2 = crate::arch::fault_addr(); }
    let from_user = stack_frame.code_segment.0 & 3 == 3;
    let cur_pid = crate::sched::current_pid();

    // ═══════════════════════════════════════════════════════════
    //  Phase 38-A: User Stack Demand Paging
    // ═══════════════════════════════════════════════════════════
    if from_user && !error_code.contains(PageFaultErrorCode::PROTECTION_VIOLATION) {
        use crate::mm::layout::{USER_STACK_BASE, USER_STACK_VIRT_SIZE};
        let slot = crate::sched::current_slot();
        let default_base = USER_STACK_BASE + (slot as u64) * USER_STACK_VIRT_SIZE;
        let stack_base = match crate::sched::task_stack_guard_bottom(slot) {
            0 => default_base,
            b => b,
        };
        let stack_top = stack_base + USER_STACK_VIRT_SIZE;
        let guard_top = stack_base + 4096;

        if cr2 >= stack_base && cr2 < stack_top {
            // 🔴 Guard Page — رفض فوري وقتل العملية
            if cr2 < guard_top {
                serial_log!("[PF] stack overflow (guard page hit) pid={} cr2={:#x}\n",
                    cur_pid, cr2);
                crate::sched::exit_current_task();
                crate::sched::yield_now();
                // SAFETY: Task exited; halting forever if yield ever falls through.
                loop { unsafe { crate::arch::halt(); } }
            }

            // P114-fix: RSP Proximity Check — نوسّع المكدس فقط إذا كان cr2 ضمن 128KB من RSP.
            let rsp = stack_frame.stack_pointer.as_u64();
            let proximity_limit: u64 = 128 * 1024;
            let in_proximity = rsp >= cr2 && rsp.saturating_sub(cr2) <= proximity_limit;

            if in_proximity {
                let page_virt = cr2 & !0xFFF;
                if let Some(frame) = crate::mm::FrameGuard::new() {
                    let aspace = crate::sched::current_aspace();
                    let flags  = crate::mm::vmm::PTE_WRITABLE
                               | crate::mm::vmm::PTE_USER
                               | crate::mm::vmm::PTE_NO_EXEC;
                    let phys = frame.paddr;
                    // SAFETY: Mapping freshly allocated user stack demand page within validated proximity band.
                    if unsafe { crate::mm::vmm::map_page_in(aspace, page_virt, phys, flags) }.is_ok() {
                        let _ = frame.commit();
                        // SAFETY: Invalidate TLB and zero newly mapped demand-paged user stack page.
                        unsafe {
                            crate::arch::flush(page_virt);
                            let _uaccess = crate::mm::user_ptr::UserAccessGuard::new();
                            core::ptr::write_bytes(page_virt as *mut u8, 0, 4096);
                        }
                        serial_log!("[PF] stack grow pid={} virt={:#x} → phys={:#x}\n",
                            cur_pid, page_virt, phys);
                        // page_fault_entry_asm تستعيد user GS تلقائياً عند العودة
                        return;
                    }
                }
                serial_log!("[PF] stack grow OOM pid={} cr2={:#x}\n", cur_pid, cr2);
            } else {
                serial_log!("[PF] stack non-proximate access pid={} cr2={:#x} rsp={:#x}\n",
                    cur_pid, cr2, rsp);
            }
        }

        // Demand Paging لصفحات PROT_LAZY ضمن نطاق Heap المستخدم
        let aspace = crate::sched::current_aspace();
        let is_write = error_code.contains(PageFaultErrorCode::CAUSED_BY_WRITE);
        if crate::mm::vmm::handle_demand_mmap_fault(aspace, cr2, is_write) {
            return;
        }
    }

    // ═══════════════════════════════════════════════════════════
    //  REQ-94: CoW (Copy-on-Write) Fault Handler
    // ═══════════════════════════════════════════════════════════
    if error_code.contains(PageFaultErrorCode::PROTECTION_VIOLATION)
        && error_code.contains(PageFaultErrorCode::CAUSED_BY_WRITE)
    {
        let aspace = crate::sched::current_aspace();
        // SAFETY: `aspace` is current task root; handles CoW private copy under #PF IF=0.
        if unsafe { crate::mm::vmm::handle_cow_fault(aspace, cr2) } {
            return;
        }
    }

    // ═══════════════════════════════════════════════════════════
    //  خطأ حقيقي — طباعة وقتل أو panic
    // ═══════════════════════════════════════════════════════════
    let mut out = VgaTextOutput;
    serial_log!("[PF] pid={} err=0x{:x} RIP=0x{:x} CR2=0x{:x} CS=0x{:x} RSP=0x{:x}\n",
        cur_pid, error_code.bits(), stack_frame.instruction_pointer.as_u64(),
        cr2, stack_frame.code_segment.0, stack_frame.stack_pointer.as_u64());
    out.write_colored("\n[PF] err=", Color::White, Color::Red);
    write_hex(&mut out, error_code.bits());
    out.write_colored(" RIP=", Color::White, Color::Red);
    write_hex(&mut out, stack_frame.instruction_pointer.as_u64());
    out.write_colored(" CR2=", Color::White, Color::Red);
    write_hex(&mut out, cr2);
    out.write_colored(" CS=", Color::White, Color::Red);
    write_hex(&mut out, stack_frame.code_segment.0 as u64);
    out.write_colored("\n", Color::White, Color::Black);

    if from_user {
        // Req #19: Fault Reflection — أرسل FaultMessage للمشرف بدل panic مباشر
        let slot = crate::sched::current_slot();
        let pid  = crate::sched::slot_pid(slot);
        crate::ipc::fault::send_fault_notification(crate::ipc::fault::FaultMessage {
            vector:     14, // #PF
            error_code: error_code.bits(),
            fault_addr: cr2,
            rip:        stack_frame.instruction_pointer.as_u64(),
            rsp:        stack_frame.stack_pointer.as_u64(),
            rflags:     0,
            task_slot:  slot,
            pid,
        });
        // [NQ5] بعد send_fault_notification، تحقق من حالة العملية
        let should_exit = !matches!(
            crate::sched::task_state(slot),
            Some(crate::sched::task::TaskState::Ready)
                | Some(crate::sched::task::TaskState::Faulted)
        );
        if should_exit {
            crate::sched::exit_current_task();
        }
        crate::sched::yield_now();
    }
    // SAFETY: Unrecoverable fault halted.
    loop { unsafe { crate::arch::halt(); } }
}

// ── معالج التايمر (IRQ0) ──────────────────────────────────────────

/// naked wrapper لـ timer IRQ — يتعامل مع swapgs بشكل صحيح سواء جاء من ring 0 أو ring 3
/// Layout مكدس المقاطعة (بدون error code):
///   [rsp+0]  = RIP
///   [rsp+8]  = CS  ← نفحص RPL هنا
///   [rsp+16] = RFLAGS
///   [rsp+24] = RSP (فقط لو من ring 3)
///   [rsp+32] = SS  (فقط لو من ring 3)
#[unsafe(naked)]
unsafe extern "C" fn timer_entry_asm() {
    core::arch::naked_asm!(
        // P175-fix: تصفير علم الاتجاه (Direction Flag) فوراً لإلزام ABI (DF=0)
        // بدونه: rep stosb/movsb في كود Rust تعمل بالاتجاه العكسي إذا كان DF=1 في Ring 3
        "cld",
        // حفظ r12 أولاً (callee-saved سيُستخدم كـ flag للـ RPL)
        "push r12",
        // حفظ caller-saved registers
        "push rax",
        "push rcx",
        "push rdx",
        "push rsi",
        "push rdi",
        "push r8",
        "push r9",
        "push r10",
        "push r11",
        // بعد 10 pushes × 8 = 80 بايت، CS في [rsp + 80 + 8] = [rsp+88]
        // (interrupt frame: RIP@[rsp+80], CS@[rsp+88], ...)
        "mov rax, [rsp + 88]",
        "and rax, 3",           // استخرج RPL
        "mov r12d, eax",        // احفظ RPL في r12 (callee-saved، محمي عبر function calls)
        "jz 42f",                // RPL=0 → من kernel → لا swapgs
        "swapgs",               // من ring 3 → نحتاج swapgs
        "42:",
        // 10 pushes × 8 = 80B + interrupt frame 40B = 120B → RSP % 16 == 8 → sub rsp, 8 للمحاذاة 16 بايت قبل call
        "sub rsp, 8",
        "call {eoi}",
        "call {tick}",
        "add rsp, 8",
        // r12 محمي عبر tick() و eoi() → نفس قيمة RPL
        "test r12d, r12d",
        "jz 43f",
        "swapgs",
        "43:",
        // استعادة بالترتيب العكسي
        "pop r11",
        "pop r10",
        "pop r9",
        "pop r8",
        "pop rdi",
        "pop rsi",
        "pop rdx",
        "pop rcx",
        "pop rax",
        "pop r12",
        "iretq",
        tick = sym timer_tick_rust,
        eoi  = sym timer_eoi_rust,
    );
}

/// الدالة الفعلية للـ tick — يُستدعى من timer_entry_asm بعد swapgs
/// P105-fix: BSP (CPU 0) calls tick(); APs call ap_schedule().
/// Prevents tick_inner (which is BSP-only) from corrupting per-CPU state on APs.
extern "C" fn timer_tick_rust() {
    // Req #25: NMI Watchdog heartbeat
    crate::platform::pc::apic::watchdog_timer_tick();
    unsafe {
        if crate::arch::current_logical_cpu_id() == 0 {
            crate::sched::tick();
        } else {
            crate::sched::ap_schedule();
        }
    }
}

/// إرسال EOI للـ PIC
extern "C" fn timer_eoi_rust() {
    unsafe { crate::platform::send_eoi(); }
}

// ── ⑤ Hardware IRQ Handlers (IRQ1-15) ────────────────────────────────
//
// كل handler يحفظ caller-saved registers، يعدّل swapgs لو من ring3،
// يستدعي dispatch_irq(n) ثم يُعيد الـ registers.
// dispatch_irq ترسل EOI وتُنبّه الـ userspace driver.

macro_rules! make_irq_handler {
    ($name:ident, $irq:expr) => {
        #[unsafe(naked)]
        unsafe extern "C" fn $name() {
            core::arch::naked_asm!(
                // P175-fix: تصفير DF فوراً (ABI x86_64 يشترط DF=0 عند كل function call)
                "cld",
                "push r12",
                "push rax", "push rcx", "push rdx",
                "push rsi", "push rdi",
                "push r8",  "push r9",  "push r10", "push r11",
                // CS offset: 10 pushes×8=80, interrupt frame RIP@80 CS@88
                "mov rax, [rsp + 88]",
                "and rax, 3",
                "mov r12d, eax",
                "jz 42f",
                "swapgs",
                "42:",
                // P95-fix: محاذاة المكدس — 10 pushes×8=80B + frame 40B = 120B → RSP%16==8
                // sub rsp,8 يُعيد المحاذاة (128B) قبل الاستدعاء وفق System V AMD64 ABI
                "sub rsp, 8",
                "mov rdi, {irq_n}",
                "call {dispatch}",
                "add rsp, 8",
                "test r12d, r12d",
                "jz 43f",
                "swapgs",
                "43:",
                "pop r11", "pop r10", "pop r9",  "pop r8",
                "pop rdi",  "pop rsi",
                "pop rdx",  "pop rcx",  "pop rax",
                "pop r12",
                "iretq",
                irq_n    = const $irq as u64,
                dispatch = sym irq_dispatch_rust,
            );
        }
    };
}

extern "C" fn irq_dispatch_rust(irq: u64) {
    crate::irq::dispatch_irq(irq as u8);
}

/// P104-fix: ماكرو مشابه لـ make_irq_handler! لكن يستدعي دالة بدلاً من irq_dispatch_rust(irq)
/// الدالة المُمررة لا تأخذ معاملات — تتحقق بنفسها من Spurious قبل dispatch
macro_rules! make_irq_handler_fn {
    ($name:ident, $handler_fn:ident) => {
        #[unsafe(naked)]
        unsafe extern "C" fn $name() {
            core::arch::naked_asm!(
                // P175-fix: DF=0 إلزامياً قبل كل استدعاء Rust
                "cld",
                "push r12",
                "push rax", "push rcx", "push rdx",
                "push rsi", "push rdi",
                "push r8",  "push r9",  "push r10", "push r11",
                "mov rax, [rsp + 88]",
                "and rax, 3",
                "mov r12d, eax",
                "jz 42f",
                "swapgs",
                "42:",
                "sub rsp, 8",
                "call {handler}",
                "add rsp, 8",
                "test r12d, r12d",
                "jz 43f",
                "swapgs",
                "43:",
                "pop r11", "pop r10", "pop r9",  "pop r8",
                "pop rdi",  "pop rsi",
                "pop rdx",  "pop rcx",  "pop rax",
                "pop r12",
                "iretq",
                handler = sym $handler_fn,
            );
        }
    };
}

make_irq_handler!(irq1_entry,  1);
make_irq_handler!(irq2_entry,  2);
make_irq_handler!(irq3_entry,  3);
make_irq_handler!(irq4_entry,  4);
make_irq_handler!(irq5_entry,  5);
make_irq_handler!(irq6_entry,  6);
// P104-fix: IRQ7 له معالج خاص يفحص Spurious قبل dispatch
// make_irq_handler!(irq7_entry,  7); ← مستبدَل بـ irq7_spurious_entry أدناه
make_irq_handler!(irq8_entry,  8);
make_irq_handler!(irq9_entry,  9);
make_irq_handler!(irq10_entry, 10);
make_irq_handler!(irq11_entry, 11);
make_irq_handler!(irq12_entry, 12);
make_irq_handler!(irq13_entry, 13);
make_irq_handler!(irq14_entry, 14);
// P104-fix: IRQ15 له معالج خاص يفحص Spurious قبل dispatch
// make_irq_handler!(irq15_entry, 15); ← مستبدَل بـ irq15_spurious_entry أدناه

/// P104-fix: معالج خاص لـ IRQ7 (Spurious Master PIC)
/// P158-fix: النظام يعمل بـ I/O APIC — مقاطعات IRQ7 الحقيقية تصل عبر APIC ولا تُسجَّل في PIC ISR
/// لذا إذا كانت check_spurious_irq7 تعيد false لا نتجاهل المقاطعة بل نُرسل LAPIC EOI
extern "C" fn irq7_spurious_check() {
    unsafe {
        if crate::platform::pc::pic::check_spurious_irq7() {
            // مقاطعة كاذبة من PIC — نتجاهلها ولا نُرسل EOI للـ PIC (السلوك الصحيح)
            // لا نُرسل LAPIC EOI لأن LAPIC لم يُصدر هذه المقاطعة
        } else {
            // P158-fix: مقاطعة حقيقية من I/O APIC (PIC محجوب) → يجب dispatch + LAPIC EOI
            crate::irq::dispatch_irq(7); // dispatch_irq يُرسل LAPIC EOI داخلياً
        }
    }
}

/// P104-fix: معالج خاص لـ IRQ15 (Spurious Slave PIC)
/// P158-fix: نفس منطق IRQ7 — I/O APIC يُصدر مقاطعات حقيقية لا تُسجَّل في PIC ISR
extern "C" fn irq15_spurious_check() {
    unsafe {
        if crate::platform::pc::pic::check_spurious_irq15() {
            // مقاطعة كاذبة — check_spurious_irq15 أرسلت EOI للـ Master PIC فقط (صحيح)
        } else {
            // P158-fix: مقاطعة حقيقية من I/O APIC → dispatch + LAPIC EOI
            crate::irq::dispatch_irq(15); // dispatch_irq يُرسل LAPIC EOI داخلياً
        }
    }
}

make_irq_handler_fn!(irq7_entry,  irq7_spurious_check);
make_irq_handler_fn!(irq15_entry, irq15_spurious_check);

// ── ⑯ IPI Handlers (vectors 0xFD, 0xFE) ────────────────────────────────
//
// IPI_TLB_FLUSH (0xFD): مسح TLB على جميع APs
// IPI_RESCHEDULE (0xFE): طلب جدولة من AP آخر

#[unsafe(naked)]
unsafe extern "C" fn ipi_tlb_entry() {
    core::arch::naked_asm!(
        // P175-fix: تصفير علم الاتجاه قبل أي استدعاء Rust لضمان صحة عمليات الذاكرة
        "cld",
        // حفظ r12 (callee-saved — يُستخدم لحفظ RPL flag عبر function calls)
        "push r12",
        // حفظ caller-saved registers (وفق System V AMD64 ABI)
        "push rax", "push rcx", "push rdx",
        "push rsi",  "push rdi",
        "push r8",   "push r9",  "push r10", "push r11",
        // 10 pushes × 8 = 80 بايت — CS في [rsp+88] (RIP@[rsp+80], CS@[rsp+88])
        "mov rax, [rsp + 88]",
        "and rax, 3",           // استخرج RPL من CS
        "mov r12d, eax",        // احفظ RPL في r12 (محمي عبر function calls)
        "jz 42f",               // RPL=0 → من kernel → لا swapgs
        "swapgs",               // من ring 3 → نحتاج swapgs
        "42:",
        // مسح TLB الكامل: إعادة كتابة CR3 بنفس قيمته — يمسح TLB بدون تعديل جدول الصفحات
        // CR3 = 0 كان خطأ قاتلاً يُعطّل ترجمة العناوين فوراً → Triple Fault
        "mov rax, cr3",
        "mov cr3, rax",
        // P95-fix: محاذاة المكدس — 10 pushes×8=80B + frame 40B = 120B → RSP%16==8
        // sub rsp,8 يُعيد المحاذاة (128B) قبل call وفق System V AMD64 ABI
        // P96-fix: tlb_eoi_rust يُرسل EOI + ينقص TLB_ACK_PENDING ذرياً لتأكيد flush
        "sub rsp, 8",
        "call {eoi}",
        "add rsp, 8",
        // استعادة swapgs لو كانت المقاطعة من ring 3
        "test r12d, r12d",
        "jz 43f",
        "swapgs",
        "43:",
        // استعادة السجلات بالترتيب العكسي الدقيق
        "pop r11", "pop r10", "pop r9", "pop r8",
        "pop rdi",  "pop rsi",
        "pop rdx",  "pop rcx",  "pop rax",
        "pop r12",
        "iretq",
        eoi = sym tlb_eoi_rust,
    );
}

#[unsafe(naked)]
unsafe extern "C" fn ipi_sched_entry() {
    core::arch::naked_asm!(
        // P175-fix: DF=0 — الاتجاه للأمام لضمان صحة rep movs/stos في Rust
        "cld",
        "push rax",
        "push rcx", "push rdx",
        "push rsi",  "push rdi",
        "push r8",   "push r9",  "push r10", "push r11", "push r12",
        // CS في [rsp + 10*8 + 8] = [rsp+88]
        "mov rax, [rsp + 88]",
        "and rax, 3",
        "mov r12d, eax",
        "jz 42f",
        "swapgs",
        "42:",
        // 10 pushes × 8 = 80B + interrupt frame 40B = 120B → RSP % 16 == 8 → sub rsp, 8 للمحاذاة 16 بايت قبل call
        "sub rsp, 8",
        "call {eoi}",
        "call {tick}",
        "add rsp, 8",
        "test r12d, r12d",
        "jz 43f",
        "swapgs",
        "43:",
        "pop r12", "pop r11", "pop r10", "pop r9", "pop r8",
        "pop rdi", "pop rsi",
        "pop rdx", "pop rcx", "pop rax",
        "iretq",
        tick = sym timer_tick_rust,
        eoi  = sym ipi_eoi_rust,
    );
}

extern "C" fn tlb_eoi_rust() {
    // P96-fix: أولاً EOI للـ LAPIC (تحرير الناقل للمقاطعات القادمة)
    // ثم تأكيد ACK للـ BSP بعد إتمام flush المكدّس بـ mov cr3
    unsafe { crate::platform::send_eoi(); }
    // إنقاص العداد الذري — البروتوكول: BSP يضبطه على AP_COUNT, APs تُنقصه إلى 0
    // Req #12: invlpg موجّه بدل flush CR3 كامل (أسرع بكثير)
    {
        let vaddr = crate::platform::pc::apic::TLB_TARGET_VADDR.load(core::sync::atomic::Ordering::Acquire);
        let pages = crate::platform::pc::apic::TLB_TARGET_PAGES.load(core::sync::atomic::Ordering::Acquire);
        unsafe {
            if vaddr != 0 && pages > 0 {
                for p in 0..pages {
                    let va = vaddr + p * 4096;
                    core::arch::asm!("invlpg [{0}]", in(reg) va, options(nostack, preserves_flags));
                }
            } else {
                // CR3 flush كامل (للتوافق مع broadcast_tlb_flush القديم)
                let cr3: u64;
                core::arch::asm!("mov {}, cr3", out(reg) cr3, options(nomem, nostack));
                core::arch::asm!("mov cr3, {}", in(reg) cr3, options(nomem, nostack));
            }
        }
    }
    crate::platform::pc::apic::TLB_ACK_PENDING.fetch_sub(1, core::sync::atomic::Ordering::Release);
}
extern "C" fn ipi_eoi_rust() {
    unsafe { crate::platform::send_eoi(); }
}

// ── ⑰ MSI Handlers (vectors 0x30..0x3F = irq 32..47) ─────────────────
//
// كل MSI handler يُرسل dispatch_irq(32+n) ثم LAPIC EOI.
// بدون هذه البوابات: Triple Fault فوري عند أول مقاطعة NVMe!

macro_rules! make_msi_handler {
    ($name:ident, $msi_n:expr) => {
        #[unsafe(naked)]
        unsafe extern "C" fn $name() {
            core::arch::naked_asm!(
                // P175-fix: تصفير DF لضمان ABI x86_64 القياسي (DF=0) في كود Rust
                "cld",
                // P157-fix: stack alignment — 10 pushes = 80 bytes + 40 bytes (iret frame)
                // = 120 bytes from RSP at entry; misaligned by 8 → push dummy for 16-byte align
                "push r12",
                "push rax", "push rcx", "push rdx",
                "push rsi", "push rdi",
                "push r8",  "push r9",  "push r10", "push r11",
                // detect ring (rsp+88 = CS in iret frame: 10 regs × 8 = 80 bytes + 8 for r12)
                "mov rax, [rsp + 88]",
                "and rax, 3",
                "mov r12d, eax",
                "jz 42f",
                "swapgs",
                "42:",
                // P157-fix: محاذاة 16-byte قبل call (RSP الحالي بعد 10 pushes = 80 bytes → محاذى)
                "sub rsp, 8",
                "mov rdi, {n}",
                "call {dispatch}",   // dispatch_irq — يُرسل LAPIC EOI داخلياً
                // P157-fix: حذف "call {eoi}" — dispatch_irq يُرسل EOI بالفعل → لا double EOI
                "add rsp, 8",
                "test r12d, r12d",
                "jz 43f",
                "swapgs",
                "43:",
                "pop r11", "pop r10", "pop r9",  "pop r8",
                "pop rdi",  "pop rsi",
                "pop rdx",  "pop rcx",  "pop rax",
                "pop r12",
                "iretq",
                n        = const $msi_n as u64,
                dispatch = sym msi_dispatch_rust,
            );
        }
    };
}

extern "C" fn msi_dispatch_rust(irq: u64) {
    // MSI irq 32..47 → dispatch_irq
    crate::irq::dispatch_irq(irq as u8);
}

make_msi_handler!(msi0_entry,   32);
make_msi_handler!(msi1_entry,   33);
make_msi_handler!(msi2_entry,   34);
make_msi_handler!(msi3_entry,   35);
make_msi_handler!(msi4_entry,   36);
make_msi_handler!(msi5_entry,   37);
make_msi_handler!(msi6_entry,   38);
make_msi_handler!(msi7_entry,   39);
make_msi_handler!(msi8_entry,   40);
make_msi_handler!(msi9_entry,   41);
make_msi_handler!(msi10_entry,  42);
make_msi_handler!(msi11_entry,  43);
make_msi_handler!(msi12_entry,  44);
make_msi_handler!(msi13_entry,  45);
make_msi_handler!(msi14_entry,  46);
make_msi_handler!(msi15_entry,  47);
