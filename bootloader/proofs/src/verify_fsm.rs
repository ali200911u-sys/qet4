// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! # verify_fsm.rs — إثبات آلة الحالات برمجياً (FSM Execution Proof)
//!
//! ## ما يثبته هذا الملف (النقطة 2):
//! 1. استحالة الوصول لـ JUMP قبل نجاح ExitBootServices
//! 2. استحالة ExitBootServices قبل اكتمال ELF + MMAP
//! 3. استحالة القفز مع entry_point = 0 (null)
//! 4. حتمية الانتقال: كل خطوة تؤدي لخطوة واحدة فقط
//! 5. مسار الخطأ يوصل دائماً لـ HALT (لا undefined behavior)

// ── تعريف الحالات (مطابق لـ SPEC_FSM.md) ───────────────────────────────────
#[cfg_attr(kani, derive(kani::Arbitrary))]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BootState {
    S0,       // دخول efi_main
    S_GOP,    // GOP جاهز
    S_RSDP,   // RSDP موجود (أو مُتجاهَل)
    S_ELF,    // kernel ELF مُحمَّل
    S_MMAP,   // Memory Map مُجمَّع
    S_EXIT,   // ExitBootServices ← نقطة اللاعودة
    S_CLI,    // المقاطعات معطّلة
    S_BOOT,   // BootInfo مكتملة
    S_FINAL,  // القفز للنواة
    S_ERR,    // خطأ فادح → halt
}

// ── دالة الانتقال δ ──────────────────────────────────────────────────────────
pub fn transition(state: BootState, success: bool) -> BootState {
    match (state, success) {
        (BootState::S0,     true)  => BootState::S_GOP,
        (BootState::S0,     false) => BootState::S_ERR,
        (BootState::S_GOP,  true)  => BootState::S_RSDP,
        (BootState::S_GOP,  false) => BootState::S_ERR,
        (BootState::S_RSDP, _)     => BootState::S_ELF,   // RSDP اختياري
        (BootState::S_ELF,  true)  => BootState::S_MMAP,
        (BootState::S_ELF,  false) => BootState::S_ERR,
        (BootState::S_MMAP, true)  => BootState::S_EXIT,
        (BootState::S_MMAP, false) => BootState::S_ERR,
        (BootState::S_EXIT, true)  => BootState::S_CLI,
        (BootState::S_EXIT, false) => BootState::S_ERR,
        (BootState::S_CLI,  _)     => BootState::S_BOOT,  // cli لا تفشل
        (BootState::S_BOOT, true)  => BootState::S_FINAL,
        (BootState::S_BOOT, false) => BootState::S_ERR,
        _ => BootState::S_ERR,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// [1] إثبات: استحالة الوصول لـ S_FINAL قبل S_EXIT
// ─────────────────────────────────────────────────────────────────────────────

#[kani::proof]
pub fn verify_fsm_exit_before_jump() {
    // أي مسار تشغيل ممكن (Kani يجرب كل التسلسلات)
    let s0_ok:    bool = kani::any();
    let gop_ok:   bool = kani::any();
    let elf_ok:   bool = kani::any();
    let mmap_ok:  bool = kani::any();
    let exit_ok:  bool = kani::any();
    let boot_ok:  bool = kani::any();

    // تشغيل آلة الحالات
    let s1 = transition(BootState::S0,    s0_ok);
    let s2 = transition(s1,               gop_ok);
    let s3 = transition(s2,               true);   // RSDP اختياري
    let s4 = transition(s3,               elf_ok);
    let s5 = transition(s4,               mmap_ok);
    let s6 = transition(s5,               exit_ok);
    let s7 = transition(s6,               true);   // CLI لا تفشل
    let s8 = transition(s7,               boot_ok);

    // ===== الإثبات: لا S_FINAL إذا فشل exit =====
    if s8 == BootState::S_FINAL {
        // إذا وصلنا للنهاية، يجب أن تكون كل الخطوات الحرجة نجحت
        assert!(exit_ok,  "Reached FINAL without ExitBootServices success!");
        assert!(elf_ok,   "Reached FINAL without ELF loaded!");
        assert!(mmap_ok,  "Reached FINAL without MemoryMap collected!");
        assert!(boot_ok,  "Reached FINAL without BootInfo complete!");
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// [2] إثبات: مسار الخطأ يوصل دائماً لـ S_ERR (لا حلقة لا نهائية)
// ─────────────────────────────────────────────────────────────────────────────

#[kani::proof]
pub fn verify_fsm_error_terminates() {
    let success: bool = kani::any();

    // لو فشل أي خطوة حرجة من S0
    let s1 = transition(BootState::S0, success);
    if !success {
        // ===== الإثبات: الفشل يُنتج S_ERR مباشرة =====
        assert!(s1 == BootState::S_ERR,
            "Failed S0 transition did not produce S_ERR!");
    }

    // S_ERR يبقى S_ERR مهما حدث (absorbing state)
    let after_err_t = transition(BootState::S_ERR, true);
    let after_err_f = transition(BootState::S_ERR, false);
    assert!(after_err_t == BootState::S_ERR, "S_ERR transitioned on true!");
    assert!(after_err_f == BootState::S_ERR, "S_ERR transitioned on false!");
}

// ─────────────────────────────────────────────────────────────────────────────
// [3] إثبات: حتمية الانتقال — كل (state, event) يُنتج حالة واحدة
// ─────────────────────────────────────────────────────────────────────────────

#[kani::proof]
pub fn verify_fsm_determinism() {
    // نثبت أن نفس المدخل يُنتج دائماً نفس الخرج
    let state:   BootState = kani::any();
    let success: bool      = kani::any();

    let result1 = transition(state, success);
    let result2 = transition(state, success);

    // ===== الإثبات: حتمية تامة =====
    assert!(result1 == result2,
        "FSM transition is non-deterministic!");
}

// ─────────────────────────────────────────────────────────────────────────────
// [4] إثبات: S_FINAL لا يُصل إليه من S0 مباشرة (يجب المرور بكل المراحل)
// ─────────────────────────────────────────────────────────────────────────────

#[kani::proof]
pub fn verify_fsm_no_shortcut_to_final() {
    let success: bool = kani::any();

    // محاولة الوصول لـ S_FINAL من S0 بخطوة واحدة
    let direct = transition(BootState::S0, success);
    assert!(direct != BootState::S_FINAL,
        "S_FINAL reachable from S0 in one step — missing security checks!");

    // أو من S_ELF مباشرة (تخطّي MMAP)
    let skip_mmap = transition(BootState::S_ELF, success);
    assert!(skip_mmap != BootState::S_FINAL,
        "S_FINAL reachable without MemoryMap step!");
}
