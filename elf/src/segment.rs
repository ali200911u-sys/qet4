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

/// بيانات مقطع التخزين المحلي للخيط (`PT_TLS`)
#[derive(Debug, Clone, Copy)]
pub struct TlsSegment {
    pub present:     bool,
    pub vaddr:       u64,
    pub file_offset: u64,
    pub file_size:   u64,
    pub mem_size:    u64,
    pub align:       u64,
}

impl TlsSegment {
    pub const fn empty() -> Self {
        TlsSegment {
            present: false,
            vaddr: 0,
            file_offset: 0,
            file_size: 0,
            mem_size: 0,
            align: 1,
        }
    }
}

/// بيانات جدول الربط وإعادة التموضع الديناميكي (`PT_DYNAMIC`)
#[derive(Debug, Clone, Copy)]
pub struct DynamicSegment {
    pub present:     bool,
    pub vaddr:       u64,
    pub file_offset: u64,
    pub mem_size:    u64,
}

impl DynamicSegment {
    pub const fn empty() -> Self {
        DynamicSegment {
            present: false,
            vaddr: 0,
            file_offset: 0,
            mem_size: 0,
        }
    }
}

/// الحد الأقصى لعدد مقاطع PT_LOAD في ملف ELF واحد
pub const MAX_SEGMENTS: usize = 8;

/// نتيجة تحليل ملف ELF — Zero-Alloc (مصفوفة ثابتة)
#[derive(Debug)]
pub struct ElfInfo {
    /// نقطة دخول البرنامج (بعد إضافة إزاحة PIE إن وُجدت)
    pub entry_point:   u64,
    /// مصفوفة المقاطع الثابتة (سعة 8 فقط)
    pub segments:      [LoadSegment; MAX_SEGMENTS],
    /// عدد المقاطع المُحلَّلة فعلياً (≤ MAX_SEGMENTS)
    pub segment_count: usize,
    /// هل الملف من نوع `ET_DYN` (PIE)؟
    pub is_pie:        bool,
    /// إزاحة الترحيل المطبقة على العناوين الافتراضية (`vaddr_new - vaddr_orig`)
    pub pie_slide:     u64,
    /// أدنى عنوان افتراضي محمّل قبل إعادة التموضع (محاذٍ للأسفل للـ 4KB لـ PIE)
    pub vaddr_min:     u64,
    /// أعلى عنوان افتراضي محمّل بعد الترحيل
    pub vaddr_max:     u64,
    /// بيانات مقطع `PT_TLS` إن وجد
    pub tls:           TlsSegment,
    /// بيانات مقطع `PT_DYNAMIC` إن وجد
    pub dynamic:       DynamicSegment,
    /// هل يحتوي الملف على `PT_INTERP`؟
    pub has_interp:    bool,
}

impl ElfInfo {
    pub const fn empty() -> Self {
        ElfInfo {
            entry_point:   0,
            segments:      [LoadSegment::zero(); MAX_SEGMENTS],
            segment_count: 0,
            is_pie:        false,
            pie_slide:     0,
            vaddr_min:     0,
            vaddr_max:     0,
            tls:           TlsSegment::empty(),
            dynamic:       DynamicSegment::empty(),
            has_interp:    false,
        }
    }
}
