// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Req #15 — Safe DMA Buffer Management & PAT Cache Control
///
/// ## المبدأ
/// بافرات الـ DMA يجب أن تكون:
/// 1. متصلة فيزيائياً (Contiguous Physical Allocator)
/// 2. مضبوطة بسمات كاش Uncacheable عبر PAT MSR (يمنع Cache Incoherency)
/// 3. مُثبَّتة (Pinned) — PROT_DMA_PINNED يمنع الترحيل أو المشاركة
/// 4. قابلة للتنظيف التلقائي (teardown) عند موت المشغل
///
/// ## PAT MSR (0x277) Programming
/// PA0=WB(06), PA1=WT(04), PA2=UC-(07), PA3=UC(00), PA4=WB, PA5=WT, PA6=WC(01), PA7=UC(00)
/// دوال الكاش: PWT(bit3)=0, PCD(bit4)=1 → اختيار PAT entry [PA2 = UC-]

use core::sync::atomic::{AtomicBool, Ordering};

/// هل تمت برمجة PAT؟
static PAT_INITIALIZED: AtomicBool = AtomicBool::new(false);

/// برمجة سجل PAT MSR — يُستدعى مرة واحدة عند إقلاع كل نواة
pub fn init_pat() {
    if PAT_INITIALIZED.load(Ordering::Relaxed) { return; }
    // SAFETY: Running in Ring 0 kernel mode; configures standard PAT cache attributes.
    unsafe { crate::arch::init_dma_cache_attrs(); }
    PAT_INITIALIZED.store(true, Ordering::Relaxed);
    crate::serial_log!("[dma] DMA cache attributes programmed\n");
}

