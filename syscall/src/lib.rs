// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// syscall/src/lib.rs
//
// qet4_syscall — حزمة نداءات النظام النقية
// ==========================================
// no_std | zero-alloc | Capability-enforced | Kani-verified

#![no_std]

pub mod error;
pub mod gate;
pub mod numbers;
pub mod router;
pub mod sanitize;

pub use error::*;
pub use gate::{check_gate, classify, SyscallClass};
pub use numbers::*;
pub use router::{dispatch, RouteDecision, SyscallArgs};
pub use sanitize::{check_user_ptr, sanitize_user_ptr, SanitizeResult, KERNEL_SPACE_START, USER_SPACE_END};

// ── اختبارات الوحدة (14 اختباراً) ────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use qet4_cap::{CSpace, Capability, CapType, CAP_READ, CAP_WRITE, CAP_GRANT};

    // ── أدوات مساعدة ────────────────────────────────────────────────

    fn empty_cs() -> CSpace { CSpace::empty() }

    fn cs_with(cap: Capability) -> CSpace {
        let mut cs = CSpace::empty();
        cs.grant(cap).unwrap();
        cs
    }

    fn args(num: u64) -> SyscallArgs {
        SyscallArgs { num, arg1: 0, arg2: 0, arg3: 0, arg4: 0 }
    }

    // ─── [1] رفض النداءات غير المعروفة ──────────────────────────────

    #[test]
    fn test_unknown_syscall_rejected() {
        let cs = empty_cs();
        let r = dispatch(SyscallArgs { num: 999, arg1: 0, arg2: 0, arg3: 0, arg4: 0 }, &cs);
        assert_eq!(r, RouteDecision::Reject(ENOSYS));
    }

    #[test]
    fn test_unknown_syscall_just_above_max() {
        let cs = empty_cs();
        let r = dispatch(SyscallArgs { num: SYS_MAX + 1, ..SyscallArgs { num: 0, arg1: 0, arg2: 0, arg3: 0, arg4: 0 } }, &cs);
        assert_eq!(r, RouteDecision::Reject(ENOSYS));
    }

    // ─── [2] مؤشر في فضاء الكرنل يُرفض ─────────────────────────────

    #[test]
    fn test_kernel_pointer_rejected() {
        let kernel_ptr = KERNEL_SPACE_START + 0x1000;
        let r = sanitize_user_ptr(kernel_ptr, 64);
        assert_eq!(r, SanitizeResult::KernelSpace);
    }

    #[test]
    fn test_kernel_pointer_in_send_rejected() {
        let cs = empty_cs();
        let r = dispatch(SyscallArgs {
            num: SYS_SEND,
            arg1: 0,
            arg2: KERNEL_SPACE_START, // ptr
            arg3: 64,                 // len
            arg4: 0,
        }, &cs);
        assert_eq!(r, RouteDecision::Reject(EFAULT));
    }

    // ─── [3] التفاف حسابي (ptr + len) يُرفض ─────────────────────────

    #[test]
    fn test_pointer_overflow_rejected() {
        // ptr قريب من USER_SPACE_END بحيث ptr+len يتجاوزه
        let ptr = USER_SPACE_END - 4;
        let len = 100u64; // يتجاوز USER_SPACE_END
        let r = sanitize_user_ptr(ptr, len);
        assert_eq!(r, SanitizeResult::Overflow);
    }

    #[test]
    fn test_max_minus_one_overflow_rejected() {
        // ptr+len يتجاوز KERNEL_SPACE_START
        let ptr = USER_SPACE_END - 1;
        let len = 0x10_0000u64; // يتجاوز بكثير
        let r = sanitize_user_ptr(ptr, len);
        assert_eq!(r, SanitizeResult::Overflow);
    }

    // ─── [4] نداءات عتادية بدون Capability تُرفض ─────────────────────

    #[test]
    fn test_irq_listen_without_cap_rejected() {
        let cs = empty_cs();
        let r = dispatch(SyscallArgs { num: SYS_IRQ_LISTEN, arg1: 5, arg2: 1, arg3: 0, arg4: 0 }, &cs);
        assert_eq!(r, RouteDecision::Reject(EPERM));
    }

    #[test]
    fn test_port_io_without_cap_rejected() {
        let cs = empty_cs();
        let r = dispatch(SyscallArgs { num: SYS_PORT_IO, arg1: 0x60, arg2: 0, arg3: 0, arg4: 0 }, &cs);
        assert_eq!(r, RouteDecision::Reject(EPERM));
    }

    #[test]
    fn test_dma_alloc_without_cap_rejected() {
        let cs = empty_cs();
        let r = dispatch(SyscallArgs { num: SYS_DMA_ALLOC, arg1: 4096, arg2: 0, arg3: 0, arg4: 0 }, &cs);
        assert_eq!(r, RouteDecision::Reject(EPERM));
    }

    // ─── [5] نداءات عتادية بـ Capability صالحة تُسمح ───────────────

    #[test]
    fn test_irq_listen_with_cap_allowed() {
        let cs = cs_with(Capability::new(CapType::Irq, 5, CAP_READ));
        let r = dispatch(SyscallArgs { num: SYS_IRQ_LISTEN, arg1: 5, arg2: 1, arg3: 0, arg4: 0 }, &cs);
        assert!(matches!(r, RouteDecision::Hardware(SYS_IRQ_LISTEN, 5, 1)));
    }

    #[test]
    fn test_port_io_with_cap_allowed() {
        let cs = cs_with(Capability::new(CapType::Io, 0, CAP_WRITE));
        let r = dispatch(SyscallArgs { num: SYS_PORT_IO, arg1: 0x60, arg2: 0, arg3: 0, arg4: 0 }, &cs);
        assert!(matches!(r, RouteDecision::Hardware(SYS_PORT_IO, _, _)));
    }

    // ─── [6] توجيه IPC صحيح ──────────────────────────────────────────

    #[test]
    fn test_send_routes_correctly() {
        let cs = empty_cs();
        let ptr = 0x0050_0000u64;
        let len = 32u64;
        let r = dispatch(SyscallArgs { num: SYS_SEND, arg1: 3, arg2: ptr, arg3: len, arg4: 0 }, &cs);
        assert_eq!(r, RouteDecision::Send(3, ptr, 32));
    }

    #[test]
    fn test_recv_routes_correctly() {
        let cs = empty_cs();
        let ptr = 0x0060_0000u64;
        let r = dispatch(SyscallArgs { num: SYS_RECV, arg1: ptr, arg2: 128, arg3: 0, arg4: 0 }, &cs);
        assert_eq!(r, RouteDecision::Recv(ptr, 128));
    }

    // ─── [7] spawn بدون Capability يُرفض ─────────────────────────────

    #[test]
    fn test_spawn_without_cap_rejected() {
        let cs = empty_cs();
        let r = dispatch(SyscallArgs { num: SYS_SPAWN, arg1: 0x400000, arg2: 4096, arg3: 0, arg4: 8 }, &cs);
        assert_eq!(r, RouteDecision::Reject(EPERM));
    }

    // ─── [8] yield و exit يعملان بدون Capability ─────────────────────

    #[test]
    fn test_yield_allowed_without_cap() {
        let cs = empty_cs();
        assert_eq!(dispatch(args(SYS_YIELD), &cs), RouteDecision::Yield);
    }

    #[test]
    fn test_exit_routes_correctly() {
        let cs = empty_cs();
        assert_eq!(dispatch(SyscallArgs { num: SYS_EXIT, arg1: 42, ..args(SYS_EXIT) }, &cs), RouteDecision::Exit(42));
    }
}

// ── إثباتات Kani ──────────────────────────────────────────────────────

#[cfg(kani)]
mod proofs {
    use super::*;
    use qet4_cap::CSpace;

    /// [1] حتمية رفض النداءات غير المعروفة — ENOSYS دائماً
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_unknown_syscall_rejection() {
        let num: u64 = kani::any();
        kani::assume(num > SYS_MAX);
        let cs = CSpace::empty();
        let args = SyscallArgs { num, arg1: 0, arg2: 0, arg3: 0, arg4: 0 };
        let r = dispatch(args, &cs);
        assert_eq!(r, RouteDecision::Reject(ENOSYS),
            "Any unknown syscall must return ENOSYS");
    }

    /// [2] استحالة قبول مؤشر الكرنل
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_kernel_pointer_sanitization() {
        let ptr: u64 = kani::any();
        let len: u64 = kani::any();
        kani::assume(ptr >= KERNEL_SPACE_START);
        kani::assume(len > 0);
        let r = sanitize_user_ptr(ptr, len);
        assert_eq!(r, SanitizeResult::KernelSpace,
            "Kernel-space pointer must always be rejected");
    }

    /// [3] أمان من الالتفاف الحسابي في (ptr + len)
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_pointer_overflow_safety() {
        let ptr: u64 = kani::any();
        let len: u64 = kani::any();
        kani::assume(len > 0);
        kani::assume(ptr < KERNEL_SPACE_START);

        // إذا حدث التفاف → يُرفض
        if ptr.checked_add(len).is_none() {
            let r = sanitize_user_ptr(ptr, len);
            assert_eq!(r, SanitizeResult::Overflow,
                "Overflow in ptr+len must always be caught");
        }
    }

    /// [4] فرض Capability للنداءات العتادية
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_capability_enforcement() {
        let cs = CSpace::empty(); // بدون أي Capability
        // النداءات العتادية الحساسة
        let sensitive = [SYS_IRQ_LISTEN, SYS_PORT_IO, SYS_DEV_MAP, SYS_DMA_ALLOC];
        let idx: usize = kani::any();
        kani::assume(idx < 4);
        let num = sensitive[idx];

        let args = SyscallArgs { num, arg1: 0, arg2: 0, arg3: 0, arg4: 0 };
        let r = dispatch(args, &cs);
        assert_eq!(r, RouteDecision::Reject(EPERM),
            "Hardware syscall without Capability must return EPERM");
    }

    /// [5] حتمية الموزع — نفس المدخلات دائماً نفس المخرجات
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_dispatch_determinism() {
        let num: u64 = kani::any();
        kani::assume(num <= SYS_MAX);
        let cs = CSpace::empty();

        let args1 = SyscallArgs { num, arg1: 0, arg2: 0, arg3: 0, arg4: 0 };
        let args2 = SyscallArgs { num, arg1: 0, arg2: 0, arg3: 0, arg4: 0 };

        let r1 = dispatch(args1, &cs);
        let r2 = dispatch(args2, &cs);

        // نفس المدخلات → نفس المخرجات
        assert_eq!(r1, r2, "Dispatch must be deterministic");
    }
}
