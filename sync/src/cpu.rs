// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// sync/src/cpu.rs
//
// تجريد حفظ/استعادة حالة المقاطعات
// ====================================
// bare-metal : pushfq + cli / popfq  (no OS)
// host/Linux : Mock آمن — cli ممنوع في Ring 3

/// قيمة حفظ حالة المقاطعات
pub type IrqFlags = usize;

// ── Bare-Metal فقط (لا Linux ولا macOS ولا Windows) ──────────────────

#[cfg(all(
    target_arch = "x86_64",
    not(target_os = "linux"),
    not(target_os = "macos"),
    not(target_os = "windows")
))]
pub mod arch {
    use super::IrqFlags;

    /// يحفظ RFLAGS ويُنفّذ cli
    #[inline(always)]
    pub unsafe fn irq_save() -> IrqFlags {
        let rflags: usize;
        core::arch::asm!(
            "pushfq",
            "pop {0}",
            "cli",
            out(reg) rflags,
            options(nomem, preserves_flags)
        );
        rflags
    }

    /// يُعيد RFLAGS (يستعيد IF)
    #[inline(always)]
    pub unsafe fn irq_restore(flags: IrqFlags) {
        // P67-fix: بدلاً من `popfq` التي تستبدل كامل RFLAGS (تُفسد ZF/CF/SF/OF/DF):
        // نفحص بت IF (Bit 9) فقط ونستدعي `sti` إذا كان مضبوطاً.
        // هذا يستعيح حالة المقاطعات دون أي تأثير على أعلام الحساب التي يعتمد عليها المترجم.
        // Linux/seL4/FreeBSD كلها تستخدم نفس الأسلوب في spinlock unlock.
        // ملاحظة: بت IF = 0x200 (Bit 9 في RFLAGS)
        if flags & 0x200 != 0 {
            core::arch::asm!("sti", options(nomem, nostack, preserves_flags));
        }
    }
}

// ── Host / Linux / Kani — Mock آمن بلا asm محظور ─────────────────────

#[cfg(not(all(
    target_arch = "x86_64",
    not(target_os = "linux"),
    not(target_os = "macos"),
    not(target_os = "windows")
)))]
pub mod arch {
    use super::IrqFlags;

    /// Mock: يُعيد 1 (يمثل IF=1 مفعلة) — آمن في Ring 3
    #[inline(always)]
    pub unsafe fn irq_save() -> IrqFlags {
        1usize
    }

    /// Mock: no-op
    #[inline(always)]
    pub unsafe fn irq_restore(_flags: IrqFlags) {}
}

/// واجهة موحدة تعمل على كل المعماريات
#[inline(always)]
pub unsafe fn irq_save() -> IrqFlags {
    arch::irq_save()
}

#[inline(always)]
pub unsafe fn irq_restore(flags: IrqFlags) {
    arch::irq_restore(flags)
}
