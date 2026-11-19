// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// vmm/src/addr.rs
//
// VirtAddr / PhysAddr — تمثيل العناوين وحسابات الكانونية
// =========================================================
//
// x86_64 4-Level Paging: العنوان الافتراضي 48 بت فعلي
//
//   63..48  47..39   38..30   29..21   20..12   11..0
//  [sign ] [PML4 ]  [PDP  ]  [PD   ]  [PT   ]  [Offset]
//   16bit   9bit     9bit     9bit     9bit     12bit
//
// القاعدة الكانونية: bits[63:48] يجب أن تكون امتداداً لـ bit[47].
// أي انتهاك → #GP (General Protection Fault).

use crate::error::VmmError;

// ── حدود فضاء العناوين ───────────────────────────────────────────────

/// أعلى عنوان كانوني للمستخدم: 0x0000_7FFF_FFFF_FFFF
pub const USER_CANONICAL_MAX:   u64 = 0x0000_7FFF_FFFF_FFFF;
/// أدنى عنوان كانوني للنواة:  0xFFFF_8000_0000_0000
pub const KERNEL_CANONICAL_MIN: u64 = 0xFFFF_8000_0000_0000;

/// قناع استخراج الـ 48 بت الفعلية
#[allow(dead_code)]
const VIRT_MASK: u64 = 0x0000_FFFF_FFFF_FFFF;

// ── استخراج الفهارس ──────────────────────────────────────────────────

/// فهرس PML4 من العنوان الافتراضي (bits 39..47)
#[inline]
pub fn pml4_idx(virt: u64) -> usize { ((virt >> 39) & 0x1FF) as usize }

/// فهرس PDP  من العنوان الافتراضي (bits 30..38)
#[inline]
pub fn pdp_idx(virt: u64) -> usize { ((virt >> 30) & 0x1FF) as usize }

/// فهرس PD   من العنوان الافتراضي (bits 21..29)
#[inline]
pub fn pd_idx(virt: u64) -> usize { ((virt >> 21) & 0x1FF) as usize }

/// فهرس PT   من العنوان الافتراضي (bits 12..20)
#[inline]
pub fn pt_idx(virt: u64) -> usize { ((virt >> 12) & 0x1FF) as usize }

/// الإزاحة داخل الصفحة (bits 0..11)
#[inline]
pub fn page_offset(virt: u64) -> u64 { virt & 0xFFF }

// ── التحقق من الكانونية ──────────────────────────────────────────────

/// هل العنوان كانوني؟ (صالح لـ x86_64)
#[inline]
pub fn is_canonical(addr: u64) -> bool {
    // bit 47 = 0 → المنطقة العلوية يجب أن تكون 0x0000
    // bit 47 = 1 → المنطقة العلوية يجب أن تكون 0xFFFF
    let sign = (addr >> 47) & 1;
    let high = addr >> 48;
    if sign == 0 { high == 0 }
    else         { high == 0xFFFF }
}

/// التحقق من الكانونية مع إرجاع خطأ صريح
#[inline]
pub fn check_canonical(addr: u64) -> Result<(), VmmError> {
    if is_canonical(addr) { Ok(()) }
    else { Err(VmmError::NonCanonical) }
}

/// التحقق من المحاذاة لـ 4KB
#[inline]
pub fn check_aligned(addr: u64) -> Result<(), VmmError> {
    if addr & 0xFFF == 0 { Ok(()) }
    else { Err(VmmError::NotAligned) }
}

/// تحقق مزدوج: كانوني + محاذى
#[inline]
pub fn check_page_addr(addr: u64) -> Result<(), VmmError> {
    check_canonical(addr)?;
    check_aligned(addr)
}

// ── إعادة تجميع العنوان (للإثباتات) ─────────────────────────────────

/// إعادة تجميع عنوان افتراضي من فهارسه — للتحقق الرياضي
pub fn assemble_virt(
    pml4: usize, pdp: usize, pd: usize, pt: usize, offset: u64
) -> u64 {
    let raw = ((pml4 as u64 & 0x1FF) << 39)
            | ((pdp  as u64 & 0x1FF) << 30)
            | ((pd   as u64 & 0x1FF) << 21)
            | ((pt   as u64 & 0x1FF) << 12)
            | (offset & 0xFFF);
    // امتداد الإشارة: bit 47
    if raw >> 47 & 1 == 1 {
        raw | 0xFFFF_0000_0000_0000
    } else {
        raw
    }
}

/// التحقق من فضاء المستخدم: ptr+len داخل نطاق آمن بدون overflow
pub fn validate_user_range(ptr: u64, len: usize) -> bool {
    if len == 0 { return true; }
    let end = match ptr.checked_add(len as u64) {
        None    => return false, // integer overflow = هجوم
        Some(e) => e,
    };
    // يجب أن يكون داخل نطاق المستخدم الكانوني فقط
    ptr <= USER_CANONICAL_MAX && end <= USER_CANONICAL_MAX + 1
}
