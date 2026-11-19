// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// elf/src/segment.rs — هياكل مقاطع التحميل والنتيجة النهائية

/// مقطع محمَّل واحد — نتيجة تحليل قطعة PT_LOAD
#[derive(Debug, Clone, Copy)]
pub struct LoadSegment {
    /// العنوان الافتراضي لربط المقطع في الذاكرة
    pub vaddr:       u64,
    /// إزاحة بيانات المقطع في ملف ELF
    pub file_offset: u64,
    /// حجم البيانات المنسوخة من الملف (قد = 0 لمقاطع BSS)
    pub file_size:   u64,
    /// حجم المقطع في الذاكرة (الفائض يُصفَّر — BSS)
    pub mem_size:    u64,
    /// هل المقطع قابل للكتابة؟ (PF_W)
    pub writable:    bool,
    /// هل المقطع قابل للتنفيذ؟ (PF_X)
    pub executable:  bool,
}

impl LoadSegment {
    pub const fn zero() -> Self {
        LoadSegment {
            vaddr: 0, file_offset: 0,
            file_size: 0, mem_size: 0,
            writable: false, executable: false,
        }
    }
}

/// الحد الأقصى لعدد مقاطع PT_LOAD في ملف ELF واحد
pub const MAX_SEGMENTS: usize = 8;

/// نتيجة تحليل ملف ELF — Zero-Alloc (مصفوفة ثابتة)
#[derive(Debug)]
pub struct ElfInfo {
    /// نقطة دخول البرنامج (e_entry)
    pub entry_point:   u64,
    /// مصفوفة المقاطع الثابتة (سعة 8 فقط)
    pub segments:      [LoadSegment; MAX_SEGMENTS],
    /// عدد المقاطع المُحلَّلة فعلياً (≤ MAX_SEGMENTS)
    pub segment_count: usize,
}

impl ElfInfo {
    pub const fn empty() -> Self {
        ElfInfo {
            entry_point:   0,
            segments:      [LoadSegment::zero(); MAX_SEGMENTS],
            segment_count: 0,
        }
    }
}
