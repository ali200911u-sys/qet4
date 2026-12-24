// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.


//! واجهة CPU Architecture الموحّدة — العقد الوحيد بين قلب النواة والمعالج.
//!
//! كل معالج جديد يضيف فقط مجلد `core/src/arch/<cpu>/` يحوي 4 ملفات قصيرة:
//!   - `mod.rs`     (التهيئة، المقاطعات، SMP، الثوابت)
//!   - `cpu.rs`     (CLI/STI/HALT، SMAP/PAN/SUM، الحواجز، العشوائية، الطابع الزمني)
//!   - `mmu.rs`     (جذر الصفحات، TLB، تشفير/قراءة PTE، نافذة المستخدم)
//!   - `context.rs` (CpuContext، ArchContext، context_switch، user_trampoline)

#[cfg(target_arch = "x86_64")]
pub mod x86_64;
#[cfg(target_arch = "x86_64")]
pub use x86_64 as current;

#[cfg(target_arch = "aarch64")]
pub mod aarch64;
#[cfg(target_arch = "aarch64")]
pub use aarch64 as current;

#[cfg(target_arch = "riscv64")]
pub mod riscv64;
#[cfg(target_arch = "riscv64")]
pub use riscv64 as current;

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64")))]
compile_error!("Unsupported target_arch — add a compact folder under core/src/arch/<cpu>/");

// ── ثوابت المعمارية ──────────────────────────────────────────────────────────
pub const ELF_MACHINE: u16 = current::ELF_MACHINE;
pub const ELF_REL_RELATIVE: u32 = current::ELF_REL_RELATIVE;

// ── واجهة CPU ────────────────────────────────────────────────────────────────
pub use current::cpu::{
    cpu_preflight,
    irq_save, irq_restore, irq_enable,
    halt, idle, memory_barrier,
    user_access_begin, user_access_end, speculation_barrier,
    set_kernel_stack,
    read_timestamp, hw_random_u64, hw_seed_u64,
    init_dma_cache_attrs, current_task_slot, write_tls_base,
};
#[cfg(target_arch = "x86_64")]
pub use current::cpu::spin_hint;

// ── واجهة MMU ────────────────────────────────────────────────────────────────
pub use current::mmu::{
    user_root, set_user_root, flush,
    PTE_WRITABLE, PTE_USER, PTE_PCD, PTE_NO_EXEC,
    PTE_WC, PTE_SHM, PTE_COW, PAGE_SIZE,
    pte_addr, pte_present, pte_is_writable, pte_make_writable_flags,
    pte_extract_flags,
    allocate_user_root_shell, free_user_root_shell,
    get_mapped_pte, get_mapped_phys, virt_to_phys,
    update_page_flags_in, set_page_flags_in, update_pte_in,
    map_page_in, unmap_page_in,
};
#[cfg(target_arch = "x86_64")]
pub use current::mmu::{PTE_PRESENT, fault_addr};
#[cfg(not(target_arch = "x86_64"))]
pub use current::mmu::flush_all;

// ── سياق المعمارية وتبديل المهام ────────────────────────────────────────────
pub use current::context::{
    ArchContext, CpuContext, build_initial_context,
    context_switch, init_fpu_subsystem,
    apply_signal_restore, dummy_arch_ctx_save_ptr,
};

// ── التهيئة ودورة حياة المعالج و SMP ──────────────────────────────────────────
pub use current::{
    early_init, init, init_interrupts, post_mm_init,
    init_smp, cpu_count,
    current_logical_cpu_id,
    get_ap_current_slot, set_ap_current_slot,
    has_1gb_pages, unmap_boot_low_half,
};
