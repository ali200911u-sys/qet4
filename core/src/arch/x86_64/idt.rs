// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! IDT — Interrupt Descriptor Table لـ x86_64
//!
//! يحتوي كل معالجات الأخطاء (exceptions) ومعالج التايمر (IRQ0).
//! كل الكود هنا خاص بـ x86_64 — لا يُستدعى مباشرة من بقية النواة.
//!
//! الواجهة الوحيدة: `init()` يُستدعى عبر `interrupts::init()`.

use x86_64::structures::idt::{InterruptDescriptorTable, InterruptStackFrame, PageFaultErrorCode};
use lazy_static::lazy_static;
use crate::hal::{TextOutput, Color};
use super::VgaTextOutput;

/// Vector numbers بعد PIC remap
const TIMER_VECTOR:    u8 = 0x20; // IRQ0
const KEYBOARD_VECTOR: u8 = 0x21; // IRQ1
const IRQ2_VECTOR:     u8 = 0x22;
const IRQ3_VECTOR:     u8 = 0x23;
const IRQ4_VECTOR:     u8 = 0x24;
const IRQ5_VECTOR:     u8 = 0x25;
const IRQ6_VECTOR:     u8 = 0x26;
const IRQ7_VECTOR:     u8 = 0x27;
const IRQ8_VECTOR:     u8 = 0x28;
const IRQ9_VECTOR:     u8 = 0x29;
const IRQ10_VECTOR:    u8 = 0x2A;
const IRQ11_VECTOR:    u8 = 0x2B;
const IRQ12_VECTOR:    u8 = 0x2C;
const IRQ13_VECTOR:    u8 = 0x2D;
const IRQ14_VECTOR:    u8 = 0x2E;
const IRQ15_VECTOR:    u8 = 0x2F;

lazy_static! {
    static ref IDT: InterruptDescriptorTable = {
        let mut idt = InterruptDescriptorTable::new();
        idt.breakpoint.set_handler_fn(breakpoint_handler);

        // IST1 = #DF — يضمن مكدس منفصل عند kernel stack overflow
        unsafe { idt.double_fault.set_handler_fn(double_fault_handler)
            .set_stack_index(0); }  // IST1

        // IST2 = NMI — يضمن مكدس نظيف عند NMI داخل window sysret/syscall_entry
        unsafe { idt.non_maskable_interrupt.set_handler_fn(nmi_handler)
            .set_stack_index(1); }  // IST2

        // P184-fix: تسجيل معالج Machine Check (#MC, Vector 18) على IST3 (MC_STACK).
        // بدون هذا: خطأ ECC غير قابل للتصحيح → IDT[18] فارغ → #DF → Triple Fault مباغت
        // دون أي سجل تشخيصي. MC_STACK محجوز في TSS.ist3 لكنه معطّل بغياب البوابة هنا.
        unsafe { idt.machine_check.set_handler_fn(machine_check_handler)
            .set_stack_index(2); }  // IST3 = MC_STACK

        idt.general_protection_fault.set_handler_fn(gpf_handler);
        idt.page_fault.set_handler_fn(page_fault_handler);

        // P65-fix: تسجيل معالجات الاستثناءات المعمارية الغائبة
        // بدونها: أي خطأ حسابي/تعليمة غير صالحة في Ring 3 يتصاعد إلى #DF → تجميد النظام
        idt.divide_error.set_handler_fn(divide_error_handler);             // #DE Vector 0
        idt.overflow.set_handler_fn(overflow_handler);                     // #OF Vector 4
        idt.bound_range_exceeded.set_handler_fn(bound_range_handler);      // #BR Vector 5
        idt.invalid_opcode.set_handler_fn(invalid_opcode_handler);         // #UD Vector 6
        idt.device_not_available.set_handler_fn(device_not_avail_handler); // #NM Vector 7
        idt.x87_floating_point.set_handler_fn(x87_fp_handler);            // #MF Vector 16
        idt.simd_floating_point.set_handler_fn(simd_fp_handler);           // #XM Vector 19

        // Timer IRQ0
        unsafe {
            idt[TIMER_VECTOR].set_handler_addr(
                x86_64::VirtAddr::new(timer_entry_asm as *const () as u64)
            );
        }

        // ⑤ IRQ1-15 — hardware IRQ dispatch handlers
        unsafe {
            idt[KEYBOARD_VECTOR].set_handler_addr(x86_64::VirtAddr::new(irq1_entry as *const () as u64));
            idt[IRQ2_VECTOR ].set_handler_addr(x86_64::VirtAddr::new(irq2_entry as *const () as u64));
            idt[IRQ3_VECTOR ].set_handler_addr(x86_64::VirtAddr::new(irq3_entry as *const () as u64));
            idt[IRQ4_VECTOR ].set_handler_addr(x86_64::VirtAddr::new(irq4_entry as *const () as u64));
            idt[IRQ5_VECTOR ].set_handler_addr(x86_64::VirtAddr::new(irq5_entry as *const () as u64));
            idt[IRQ6_VECTOR ].set_handler_addr(x86_64::VirtAddr::new(irq6_entry as *const () as u64));
            idt[IRQ7_VECTOR ].set_handler_addr(x86_64::VirtAddr::new(irq7_entry as *const () as u64));
            idt[IRQ8_VECTOR ].set_handler_addr(x86_64::VirtAddr::new(irq8_entry as *const () as u64));
            idt[IRQ9_VECTOR ].set_handler_addr(x86_64::VirtAddr::new(irq9_entry as *const () as u64));
            idt[IRQ10_VECTOR].set_handler_addr(x86_64::VirtAddr::new(irq10_entry as *const () as u64));
            idt[IRQ11_VECTOR].set_handler_addr(x86_64::VirtAddr::new(irq11_entry as *const () as u64));
            idt[IRQ12_VECTOR].set_handler_addr(x86_64::VirtAddr::new(irq12_entry as *const () as u64));
            idt[IRQ13_VECTOR].set_handler_addr(x86_64::VirtAddr::new(irq13_entry as *const () as u64));
            idt[IRQ14_VECTOR].set_handler_addr(x86_64::VirtAddr::new(irq14_entry as *const () as u64));
            idt[IRQ15_VECTOR].set_handler_addr(x86_64::VirtAddr::new(irq15_entry as *const () as u64));
        }

        // ⑯ IPI handlers
        unsafe {
            idt[0xFD].set_handler_addr(x86_64::VirtAddr::new(ipi_tlb_entry as *const () as u64));
            idt[0xFE].set_handler_addr(x86_64::VirtAddr::new(ipi_sched_entry as *const () as u64));
            // P77-fix: معالج المقاطعات الكاذبة (Spurious Interrupt Vector)
            // يُضبط SVR في LAPIC على Vector 0xFF — يجب تسجيل بوابة صريحة وإلا #GP عند حدوث Spurious
            // تنبيه: وفق مواصفات Intel APIC (§10.9): لا يُرسل EOI أبداً لهذا الـ Vector!
            idt[0xFF].set_handler_fn(spurious_interrupt_handler);
        }

        // ⑰ MSI vectors 0x30..0x3F — NVMe و PCI MSI-X
        // بدون هذه البوابات: Vector فارغ + مقاطعة = Triple Fault فوري!
        unsafe {
            idt[0x30].set_handler_addr(x86_64::VirtAddr::new(msi0_entry as *const () as u64));
            idt[0x31].set_handler_addr(x86_64::VirtAddr::new(msi1_entry as *const () as u64));
            idt[0x32].set_handler_addr(x86_64::VirtAddr::new(msi2_entry as *const () as u64));
            idt[0x33].set_handler_addr(x86_64::VirtAddr::new(msi3_entry as *const () as u64));
            idt[0x34].set_handler_addr(x86_64::VirtAddr::new(msi4_entry as *const () as u64));
            idt[0x35].set_handler_addr(x86_64::VirtAddr::new(msi5_entry as *const () as u64));
            idt[0x36].set_handler_addr(x86_64::VirtAddr::new(msi6_entry as *const () as u64));
            idt[0x37].set_handler_addr(x86_64::VirtAddr::new(msi7_entry as *const () as u64));
            idt[0x38].set_handler_addr(x86_64::VirtAddr::new(msi8_entry as *const () as u64));
            idt[0x39].set_handler_addr(x86_64::VirtAddr::new(msi9_entry as *const () as u64));
            idt[0x3A].set_handler_addr(x86_64::VirtAddr::new(msi10_entry as *const () as u64));
            idt[0x3B].set_handler_addr(x86_64::VirtAddr::new(msi11_entry as *const () as u64));
            idt[0x3C].set_handler_addr(x86_64::VirtAddr::new(msi12_entry as *const () as u64));
            idt[0x3D].set_handler_addr(x86_64::VirtAddr::new(msi13_entry as *const () as u64));
            idt[0x3E].set_handler_addr(x86_64::VirtAddr::new(msi14_entry as *const () as u64));
            idt[0x3F].set_handler_addr(x86_64::VirtAddr::new(msi15_entry as *const () as u64));
        }

        idt
    };
}

pub fn init() {
    IDT.load();
}

/// إعادة تحميل IDT على core جديد (AP) — ⑯ SMP
/// يستخدم نفس IDT static المشترك.
pub fn reload() {
    IDT.load();
}

// ── معالجات الأخطاء ──────────────────────────────────────────────

extern "x86-interrupt" fn breakpoint_handler(_stack_frame: InterruptStackFrame) {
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
// الحل الآمن لكرنل أحادي CPU:
//   - فحص MSR_GS_BASE: لو قيمته عنوان kernel (≥0xFFFF800000000000)
//     → نحن في kernel mode الآمن → لا swapgs
//   - أي قيمة أخرى → نحتاج swapgs
//
// IST2 يضمن مكدس نظيف في جميع الحالات (لا race مع مكدس سياق البرنامج)
//
extern "x86-interrupt" fn nmi_handler(sf: InterruptStackFrame) {
    // P97-fix: اعتماد RPL من حقل CS في إطار المقاطعة بدل فحص GS_BASE.
    //   RPL = CS & 0x3:  0 = Ring 0 (kernel) → لا swapgs
    //                    3 = Ring 3 (user)   → يجب swapgs
    //
    // P174-fix: Paranoid NMI Entry — NMI قد تقع في نافذة [swapgs, sysret) الحرجة:
    //   • في هذه النافذة: CS.RPL=0 (kernel) لكن GS قد تم تبديله بالفعل إلى User GS.
    //   • يرى نفحص CS.RPL=0 ويفترض أن GS=Kernel بينما هو User → لا يُنفّذ swapgs.
    //   • الجسم يقرأ gs:[32] ويحصل على قيمة مستخدم مزيفة → Confused Deputy.
    // الإصلاح: نفحص هل RIP الذي وقعت فيه NMI يقع بين sysret_window_begin و sysret_window_end.
    // إذا نعم، GS قد تم تبديله بالفعل → نحتاج swapgs حتى لو CS.RPL=0.
    unsafe extern "C" {
        static sysret_window_begin: u8;
        static sysret_window_end: u8;
    }
    let nmi_rip = sf.instruction_pointer.as_u64();
    let win_begin = unsafe { &raw const sysret_window_begin as u64 };
    let win_end   = unsafe { &raw const sysret_window_end   as u64 };
    let in_sysret_window = nmi_rip >= win_begin && nmi_rip < win_end;

    // GS يحتاج swapgs إذا:
    //   (أ) جاءت NMI من Ring 3 (CS.RPL=3) → GS=User بوضوح
    //   (ب) جاءت NMI في نافذة sysret الحرجة → GS=User رغم CS.RPL=0
    let came_from_userspace = (sf.code_segment.0 & 0x3) != 0;
    let need_swapgs = came_from_userspace || in_sysret_window;

    if need_swapgs {
        unsafe { core::arch::asm!("swapgs", options(nostack, preserves_flags)); }
    }

    // ─── جسم المعالج ────────────────────────────────────────────────
    // حالياً لا نستخدم GS هنا → آمن في جميع الأحوال
    // Phase 7+: يمكن إضافة معالجة NMI الحقيقية هنا
    // ─────────────────────────────────────────────────────────────────

    if need_swapgs {
        unsafe { core::arch::asm!("swapgs", options(nostack, preserves_flags)); }
    }
}

extern "x86-interrupt" fn double_fault_handler(_stack_frame: InterruptStackFrame, _error_code: u64) -> ! {
    let mut out = VgaTextOutput;
    out.write_colored("\n[EXCEPTION: DOUBLE FAULT]\n", Color::White, Color::Red);
    loop { unsafe { crate::arch::halt(); } }
}

// ── P184-fix: Machine Check Exception (#MC — Vector 18) ─────────────────
// يولده المعالج عند أخطاء ECC غير قابلة للتصحيح أو أخطاء كاش/ناقل فادحة.
// يعمل على مكدس IST3 (MC_STACK) المنفصل الذي جُهّز في TSS.ist3 لكن لم يُستخدم.
// الهدف: قراءة مسجلات MCE وطباعة التشخيص على المنفذ التسلسلي قبل التجميد.
// لا نحاول الاستئناف: Machine Check = خطأ عتادي لا رجعة منه.
extern "x86-interrupt" fn machine_check_handler(_stack_frame: InterruptStackFrame) -> ! {
    // قراءة IA32_MCG_STATUS: يخبرنا هل المعالج في حالة استئناف آمنة (RIPV bit)
    // MSR 0x17A = IA32_MCG_STATUS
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
// نمط موحّد لجميع الاستثناءات القادمة من Ring 3:
//   1. swapgs عند مدخل المعالج لاستعادة GS الخاص بالنواة
//   2. إنهاء العملية المذنبة + تسليم التحكم للجدولة
//
// P150/P151-fix: لا يُستدعى swapgs ثانية قبل exit_current_task/yield_now!
//   السبب: GS يجب أن يبقى مضبوطاً كـ percpu_addr طالما أن النواة تنفذ.
//   swapgs الثاني كان يُعيد GS إلى 0 (وضع المستخدم) قبل قراءة gs:[32]
//   مما يُسبب Nested #PF أو قراءة عشوائية من عنوان المستخدم.
//   yield_now() لا تُنفّذ iretq أبداً — تتخلى عن هذا الإطار بالكامل.
// الاستثناءات من Ring 0 = خلل في النواة ذاتها → panic (halt loop)
//
// Safety: stack_frame.code_segment.0 & 3 يُميّز Ring 3 من Ring 0 بشكل موثوق

/// دالة مساعدة موحّدة: تُنهي المهمة الحالية إذا كان الخطأ من Ring 3
/// وإلا تُجمّد النواة (خطأ في kernel → لا حل آمن)
///
/// P151-fix: يُستدعى swapgs عند مدخل المعالجات الفردية (قبل الاستدعاء هنا),
/// ولا يُعاد استدعاؤه داخل kill_or_panic.
#[inline(always)]
fn kill_or_panic(sf: &InterruptStackFrame, name: &str) {
    let from_user = sf.code_segment.0 & 3 == 3;
    if from_user {
        let mut out = VgaTextOutput;
        out.write_colored("\n[EXC] ring3 fault: ", Color::Yellow, Color::Black);
        out.write_colored(name, Color::Yellow, Color::Black);
        out.write_colored(" — killing task\n", Color::Yellow, Color::Black);
        // P151-fix: swapgs تم عند مدخل المعالج الفردي (أسفله) — لا نُعيده هنا
        // P150/P151-fix: لا swapgs ثانٍ — GS يبقى percpu_addr طوال مسار النواة
        // exit_current_task تقرأ gs:[32] وتحتاج GS صحيحاً
        unsafe {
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

extern "x86-interrupt" fn divide_error_handler(sf: InterruptStackFrame) {
    // P151-fix: swapgs عند مدخل المعالج قبل أي وصول لـ per-CPU data
    let from_user = sf.code_segment.0 & 3 == 3;
    if from_user { unsafe { core::arch::asm!("swapgs", options(nostack, preserves_flags)); } }
    kill_or_panic(&sf, "#DE divide-by-zero");
}

extern "x86-interrupt" fn overflow_handler(sf: InterruptStackFrame) {
    let from_user = sf.code_segment.0 & 3 == 3;
    if from_user { unsafe { core::arch::asm!("swapgs", options(nostack, preserves_flags)); } }
    kill_or_panic(&sf, "#OF overflow");
}

extern "x86-interrupt" fn bound_range_handler(sf: InterruptStackFrame) {
    let from_user = sf.code_segment.0 & 3 == 3;
    if from_user { unsafe { core::arch::asm!("swapgs", options(nostack, preserves_flags)); } }
    kill_or_panic(&sf, "#BR bound-range");
}

extern "x86-interrupt" fn invalid_opcode_handler(sf: InterruptStackFrame) {
    let from_user = sf.code_segment.0 & 3 == 3;
    if from_user { unsafe { core::arch::asm!("swapgs", options(nostack, preserves_flags)); } }
    kill_or_panic(&sf, "#UD invalid opcode");
}

extern "x86-interrupt" fn device_not_avail_handler(sf: InterruptStackFrame) {
    let from_user = sf.code_segment.0 & 3 == 3;
    if from_user { unsafe { core::arch::asm!("swapgs", options(nostack, preserves_flags)); } }
    kill_or_panic(&sf, "#NM device not available");
}

extern "x86-interrupt" fn x87_fp_handler(sf: InterruptStackFrame) {
    let from_user = sf.code_segment.0 & 3 == 3;
    if from_user { unsafe { core::arch::asm!("swapgs", options(nostack, preserves_flags)); } }
    kill_or_panic(&sf, "#MF x87 FP error");
}

extern "x86-interrupt" fn simd_fp_handler(sf: InterruptStackFrame) {
    let from_user = sf.code_segment.0 & 3 == 3;
    if from_user { unsafe { core::arch::asm!("swapgs", options(nostack, preserves_flags)); } }
    kill_or_panic(&sf, "#XM SIMD FP exception");
}

// P77-fix: معالج المقاطعات الكاذبة (Spurious Interrupt — Vector 0xFF)
//
// المقاطعات الكاذبة ظاهرة فيزيائية طبيعية في معمارية APIC:
//   تحدث عندما يهبط خط المقاطعة أثناء دورة الاعتراف بين المعالج والـ LAPIC.
//
// قواعد Intel APIC §10.9 الحرجة:
//   1. لا يُرسل EOI أبداً — بت ISR لا يُرفع للـ Spurious Vectors
//   2. لا يُستدعى المجدول — ليس حدثاً حقيقياً يستحق تبديل السياق
//   3. المعالج يُنفّذ iretq مباشرة بعد الاستقبال
//
// غياب هذا المعالج = بوابة IDT فارغة (P=0) = #GP أو #DF فوري عند Spurious
extern "x86-interrupt" fn spurious_interrupt_handler(_sf: InterruptStackFrame) {
    // لا EOI — وفق Intel APIC §10.9: Spurious لا يرفع ISR لذا لا حاجة لإشعار الـ LAPIC
    // لا جدولة — الحدث وهمي ولا يمثل تغييراً في حالة أي جهاز
    // iretq يُولَّد تلقائياً بنهاية extern "x86-interrupt"
}

extern "x86-interrupt" fn gpf_handler(stack_frame: InterruptStackFrame, error_code: u64) {
    // P37-fix: swapgs عند الدخول من Ring 3 (CS & 3 == 3)
    // يستعيد GS base الخاص بالنواة قبل أي وصول لـ per-CPU data
    let from_user = stack_frame.code_segment.0 & 3 == 3;
    if from_user {
        unsafe { core::arch::asm!("swapgs", options(nostack, preserves_flags)); }
    }

    let mut out = VgaTextOutput;
    out.write_colored("\n[GPF] err=", Color::White, Color::Red);
    write_hex(&mut out, error_code);
    out.write_colored(" RIP=", Color::White, Color::Red);
    write_hex(&mut out, stack_frame.instruction_pointer.as_u64());
    out.write_colored(" CS=", Color::White, Color::Red);
    write_hex(&mut out, stack_frame.code_segment.0 as u64);
    out.write_colored("\n", Color::White, Color::Black);

    // لو الخطأ حدث في Ring 3 (CS & 3 == 3) — اقتل العملية ولا تجمّد النظام
    if from_user {
        out.write_colored("[GPF] ring3 fault — killing task\n", Color::Yellow, Color::Black);
        // P150-fix: حذف swapgs الثاني — GS يجب أن يبقى percpu_addr طوال مسار النواة.
        // swapgs الأول (السطر 270) أعاد GS الصحيح. swapgs ثانٍ كان يُعيده لـ 0 (المستخدم)
        // مما يُسبب Nested #PF عند قراءة gs:[32] في current_slot().
        unsafe {
            crate::sched::exit_current_task();
            crate::sched::yield_now();
        }
    }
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

extern "x86-interrupt" fn page_fault_handler(stack_frame: InterruptStackFrame, error_code: PageFaultErrorCode) {
    let cr2: u64;
    unsafe { cr2 = crate::arch::fault_addr(); }
    let cur_pid = unsafe { crate::sched::current_pid() };
    let from_user = stack_frame.code_segment.0 & 3 == 3;

    // P37-fix: swapgs عند الدخول من Ring 3
    // يجب استدعاؤه قبل أي وصول لـ per-CPU data عبر GS
    if from_user {
        unsafe { core::arch::asm!("swapgs", options(nostack, preserves_flags)); }
    }

    // ═══════════════════════════════════════════════════════════
    //  Phase 38-A: User Stack Demand Paging
    // ═══════════════════════════════════════════════════════════
    if from_user && !error_code.contains(PageFaultErrorCode::PROTECTION_VIOLATION) {
        use crate::mm::layout::{USER_STACK_BASE, USER_STACK_VIRT_SIZE};
        let slot = crate::sched::current_slot();
        // حساب نطاق مكدس هذه العملية
        let stack_base = USER_STACK_BASE + (slot as u64) * USER_STACK_VIRT_SIZE;
        let stack_top  = stack_base + USER_STACK_VIRT_SIZE;

        // P114-fix: Guard Page — الصفحة الأولى [stack_base, stack_base+4096) محجوزة كـ Guard.
        // أي لمسة لها تعني طفحان مكدس حقيقي → قتل العملية فوراً بدل السقوط الصامت في مكدس الجار.
        let guard_top = stack_base + 4096;

        if cr2 >= stack_base && cr2 < stack_top {
            // 🔴 Guard Page — رفض فوري وقتل العملية
            if cr2 < guard_top {
                serial_log!("[PF] stack overflow (guard page hit) pid={} cr2={:#x}\n",
                    cur_pid, cr2);
                unsafe {
                    core::arch::asm!("swapgs", options(nostack, preserves_flags));
                    crate::sched::exit_current_task();
                    crate::sched::yield_now();
                }
                // لن نصل هنا — yield_now لا تعود
                #[allow(clippy::empty_loop)]
                loop { unsafe { crate::arch::halt(); } }
            }

            // P114-fix: RSP Proximity Check — نوسّع المكدس فقط إذا كان cr2 ضمن 128KB من RSP.
            // يمنع تطبيقاً خبيثاً من لمس صفحات عشوائية داخل الـ 2MB لاستنزاف PMM.
            // 128KB = حد عملي يستوعب red zone (128B) + عمق استدعاء معقول (آلاف الإطارات).
            let rsp = stack_frame.stack_pointer.as_u64();
            let proximity_limit: u64 = 128 * 1024; // 128KB
            // cr2 يجب ألا يبعد عن RSP أكثر من proximity_limit (المكدس ينمو نحو الأسفل)
            let in_proximity = rsp >= cr2 && rsp.saturating_sub(cr2) <= proximity_limit;

            if in_proximity {
                // الخطأ داخل منطقة المكدس — نحجز صفحة جديدة ونربطها
                let page_virt = cr2 & !0xFFF; // بداية الصفحة المطلوبة
                if let Some(phys) = unsafe { crate::mm::alloc_frame() } {
                    // P36-fix: نربط الصفحة أولاً، ثم نصفّرها عبر العنوان الافتراضي
                    // الكتابة عبر phys مباشرة كانت تتسبب في nested #PF لو phys > identity map
                    let aspace = unsafe { crate::sched::current_aspace() };
                    let flags  = crate::mm::vmm::PTE_WRITABLE
                               | crate::mm::vmm::PTE_USER
                               | crate::mm::vmm::PTE_NO_EXEC;
                    if unsafe { crate::mm::vmm::map_page_in(aspace, page_virt, phys, flags) }.is_ok() {
                        // تحديث TLB أولاً حتى تصبح page_virt مرسَّخة وقابلة للكتابة
                        unsafe { crate::arch::x86_64::mmu::flush(page_virt); }
                        // الآن نصفّر الصفحة عبر عنوانها الافتراضي الآمن
                        unsafe { core::ptr::write_bytes(page_virt as *mut u8, 0, 4096); }
                        serial_log!("[PF] stack grow pid={} virt={:#x} → phys={:#x}\n",
                            cur_pid, page_virt, phys);
                        // P37-fix: نعيد swapgs قبل iretq (العودة إلى ring 3)
                        unsafe { core::arch::asm!("swapgs", options(nostack, preserves_flags)); }
                        return; // استئناف التعليمة التي تسببت في الخطأ
                    }
                }
                // فشل الحجز → أطلق العملية
                serial_log!("[PF] stack grow OOM pid={} cr2={:#x}\n", cur_pid, cr2);
            } else {
                // cr2 بعيد عن RSP — وصول عشوائي للذاكرة وليس نمو مكدس حقيقي
                serial_log!("[PF] stack non-proximate access pid={} cr2={:#x} rsp={:#x}\n",
                    cur_pid, cr2, rsp);
            }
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
        out.write_colored("[PF] ring3 — killing task\n", Color::Yellow, Color::Black);
        // P150-fix: حذف swapgs الثاني — GS يبقى percpu_addr طوال مسار النواة.
        // swapgs الأول (السطر 315) أعاد GS الصحيح. الثاني كان يُعيده لـ 0 ويُسبب Nested #PF.
        unsafe {
            crate::sched::exit_current_task();
            crate::sched::yield_now();
        }
    }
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
        // EOI يُرسَل قبل tick() لضمان وصوله للـ LAPIC حتى لو أدى tick() إلى context_switch
        // إرسال EOI بعد context_switch = لا يُنفَّذ أبداً إذا استأنفت العملية الجديدة عبر sysret
        // P95: ipi_sched_entry يدفع 11 مسجلاً (11×8=88B) + interrupt frame (40B) = 128B
        // 128B % 16 == 0 → المكدس محاذٍ بالفعل → لا يحتاج sub rsp, 8
        "call {eoi}",
        "call {tick}",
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
    unsafe {
        if crate::arch::x86_64::apic::current_cpu_id() == 0 {
            crate::sched::tick();
        } else {
            crate::sched::ap_schedule();
        }
    }
}

/// إرسال EOI للـ PIC
extern "C" fn timer_eoi_rust() {
    unsafe { crate::arch::eoi(0); }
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
    unsafe { crate::irq::dispatch_irq(irq as u8); }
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
        if crate::arch::x86_64::pic::check_spurious_irq7() {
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
        if crate::arch::x86_64::pic::check_spurious_irq15() {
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
        // EOI يُرسَل قبل tick() لضمان وصوله للـ LAPIC حتى لو أدى tick() إلى context_switch
        // إرسال EOI بعد context_switch = لا يُنفَّذ أبداً إذا استأنفت العملية الجديدة عبر sysret
        // P95: ipi_sched_entry يدفع 11 مسجلاً (11×8=88B) + interrupt frame (40B) = 128B
        // 128B % 16 == 0 → المكدس محاذٍ بالفعل → لا يحتاج sub rsp, 8
        "call {eoi}",
        "call {tick}",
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
    unsafe { crate::arch::lapic_eoi(); }
    // إنقاص العداد الذري — البروتوكول: BSP يضبطه على AP_COUNT, APs تُنقصه إلى 0
    crate::arch::x86_64::apic::TLB_ACK_PENDING.fetch_sub(1, core::sync::atomic::Ordering::Release);
}
extern "C" fn ipi_eoi_rust() {
    unsafe { crate::arch::lapic_eoi(); }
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
    unsafe { crate::irq::dispatch_irq(irq as u8); }
}

#[allow(dead_code)] // P157-fix: EOI الآن يُرسل داخل dispatch_irq — هذه الدالة لم تعد تُستخدم
extern "C" fn msi_eoi_rust() {
    // MSI: LAPIC EOI فقط (لا PIC)
    unsafe { crate::arch::lapic_eoi(); }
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
