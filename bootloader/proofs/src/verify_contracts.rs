// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// bootloader/proofs/src/verify_contracts.rs
//
// 🔒 Contract Proofs — التحقق العقدي على الكود المشترك الحقيقي
//
// يستخدم crate::core_lib التي تُضمَّن مباشرةً من:
//   bootloader/core/src/lib.rs
//
// أي تغيير في lib.rs يؤثر هنا فوراً وتلقائياً — لا نسخ يدوي.
//
// حالة الـ assumes بالتفصيل:
// - contract_segment_*: جميع المدخلات حرة بالكامل (u64 كامل) — validate_segment
//   تحتوي فقط على مقارنات وchecked_add، فـ CBMC يحلها بثوانٍ بلا assumes
// - contract_elf_header_*: ph_count ≤ 32 فقط (الضرب ph_count * ph_entsize)
// - contract_mmap_descriptor_*: u64 حر بالكامل ✅
// - contract_framebuffer_*: مقيدة بنطاق 4K (pitch*height = ضرب رمزي × رمزي ثقيل)
//   الدقة المثبتة: width ≤ 3840, height ≤ 2160 (4K كامل)

use crate::core_lib::{
    validate_elf_header, validate_segment, validate_framebuffer,
    validate_mmap_descriptor, validate_pie_virtual_window, validate_pie_entry,
    ct_eq_32, calc_ph_pos, ceil_div_4096,
    KERNEL_AREA_START, KERNEL_AREA_END, KERNEL_VIRT_BASE, KERNEL_DPM_BASE,
    KERNEL_KSTACK_BASE, KASLR_ALIGN, EFI_DESCRIPTOR_MIN_SIZE,
};

// ─────────────────────────────────────────────────────────────────────────────
// [1] Contract: validate_elf_header
// ─────────────────────────────────────────────────────────────────────────────

/// ∀ مدخلات (نطاق واقعي): إذا قبلت → جدول PH داخل الملف رياضياً
#[kani::proof]
fn contract_elf_header_accept_implies_safe() {
    let magic:      u32 = kani::any();
    let e_machine:  u16 = kani::any();
    let e_type:     u16 = kani::any();
    let ph_count:   u16 = kani::any();
    let ph_entsize: u16 = kani::any();
    let ph_offset:  u64 = kani::any();
    let file_size:  u64 = kani::any();

    // نطاق واقعي: ph_count و ph_entsize صغيران نسبياً
    // (أي ملف ELF حقيقي < 32 segment و < 256 byte/entry)
    kani::assume(ph_count   <= 32);
    kani::assume(ph_entsize <= 256);
    // file_size و ph_offset حرة بالكامل — CBMC يثبت ضدهما

    if validate_elf_header(magic, e_machine, e_type, ph_count, ph_entsize, ph_offset, file_size).is_ok() {
        assert!(magic == 0x464C_457F);
        assert!(e_machine == 0x003E);
        // [Issue-2 Fix]: يقبل ET_EXEC=2 وET_DYN=3 (PIE kernels)
        assert!(e_type == 2 || e_type == 3);
        assert!(ph_count > 0);
        assert!(ph_entsize >= 56);
        let ph_end = (ph_count as u64).checked_mul(ph_entsize as u64)
            .and_then(|s| ph_offset.checked_add(s));
        assert!(ph_end.is_some());
        assert!(ph_end.unwrap() <= file_size);
    }
}

/// ∀ magic خاطئ (u32 حر): مرفوض دائماً
#[kani::proof]
fn contract_elf_header_rejects_bad_magic() {
    let magic: u32 = kani::any();
    kani::assume(magic != 0x464C_457F);
    assert!(validate_elf_header(magic, 0x003E, 2, 1, 56, 64, 1024).is_err());
}

/// ∀ ملف مقطوع: جدول PH يتجاوزه → مرفوض
#[kani::proof]
fn contract_elf_header_rejects_truncated_file() {
    let ph_offset:  u64 = kani::any();
    let ph_count:   u16 = kani::any();
    let ph_entsize: u16 = kani::any();
    let file_size:  u64 = kani::any();
    kani::assume(ph_entsize >= 56);
    kani::assume(ph_count > 0);
    kani::assume(ph_count   <= 32);
    let table_end = (ph_count as u64).saturating_mul(ph_entsize as u64)
        .saturating_add(ph_offset);
    kani::assume(table_end > file_size);
    assert!(validate_elf_header(0x464C_457F, 0x003E, 2, ph_count, ph_entsize, ph_offset, file_size).is_err());
}

// ─────────────────────────────────────────────────────────────────────────────
// [2] Contract: validate_segment
// ─────────────────────────────────────────────────────────────────────────────

/// ∀ مدخلات (u64 حر بالكامل): إذا قبلت → الشروط الخمسة محققة رياضياً
/// validate_segment تحتوي فقط على مقارنات وchecked_add — لا ضرب ولا تكرار
/// ∴ CBMC يثبتها على كامل مجال u64 بدون بطء
#[kani::proof]
fn contract_segment_accept_implies_safe() {
    // جميع المدخلات حرة بالكامل — كامل مجال u64
    let p_type:    u32 = kani::any();
    let p_offset:  u64 = kani::any();
    let p_filesz:  u64 = kani::any();
    let p_memsz:   u64 = kani::any();
    let p_paddr:   u64 = kani::any();
    let file_size: u64 = kani::any();

    if validate_segment(p_type, p_offset, p_filesz, p_memsz, p_paddr, file_size).is_ok()
        && p_type == 1 && p_memsz > 0
    {
        // [1] filesz ≤ memsz
        assert!(p_filesz <= p_memsz);
        // [2] لا قراءة خارج الملف
        if p_filesz > 0 {
            let ef = p_offset.checked_add(p_filesz);
            assert!(ef.is_some() && ef.unwrap() <= file_size);
        }
        // [3] العنوان ≥ KERNEL_AREA_START (1MB)
        // ملاحظة [Issue-2 Fix]: لا حارس أعلى (KERNEL_AREA_END) في validate_segment —
        // البوتلودر يدعم كرنل قابل للنقل (Relocatable/PIE) قد يُحمَّل في أي عنوان ≥ 1MB.
        // الحارس القديم (≤ 32MB) أُزيل لدعم AllocateAnyPages fallback.
        assert!(p_paddr >= KERNEL_AREA_START);
        // [3b] لا overflow في نهاية القطعة
        let em = p_paddr.checked_add(p_memsz);
        assert!(em.is_some()); // overflow مستحيل إذا قبلت validate_segment
        // [4] محاذاة الصفحة
        assert!(p_paddr % 4096 == 0);
    }
}

/// [Issue-2 Fix]: validate_segment لا تفرض حداً أعلى (KERNEL_AREA_END) —
/// الكرنل قابل للنقل (PIE/Relocatable) ويُحمَّل عبر AllocateAnyPages.
/// البرهان المحدَّث: ∀ قطعة عنوانها < KERNEL_AREA_START → مرفوضة
#[kani::proof]
fn contract_segment_rejects_below_kernel() {
    let p_paddr: u64 = kani::any();
    let p_memsz: u64 = kani::any();
    kani::assume(p_paddr < KERNEL_AREA_START); // دون 1MB
    kani::assume(p_memsz > 0);
    assert!(validate_segment(1, 0, p_memsz, p_memsz, p_paddr, 0x400000).is_err());
}

/// ∀ قراءة تتجاوز الملف (u64 حر): مرفوضة
#[kani::proof]
fn contract_segment_rejects_beyond_file() {
    let p_offset:  u64 = kani::any();
    let p_filesz:  u64 = kani::any();
    let file_size: u64 = kani::any();
    kani::assume(p_filesz > 0);
    kani::assume(p_offset.saturating_add(p_filesz) > file_size);
    assert!(validate_segment(1, p_offset, p_filesz, p_filesz, 0x100000, file_size).is_err());
}

/// ∀ عنوان غير محاذٍ (u64 حر): مرفوض
#[kani::proof]
fn contract_segment_rejects_unaligned_paddr() {
    let paddr: u64 = kani::any();
    kani::assume(paddr % 4096 != 0);
    kani::assume(paddr >= KERNEL_AREA_START);
    // [Issue-2 Fix]: لا حارس أعلى (KERNEL_AREA_END) — البوتلودر يدعم PIE/Relocatable
    // الرفض يقع بسبب المحاذاة (شرط [4] في validate_segment) لا بسبب الحد الأعلى
    assert!(validate_segment(1, 0, 100, 100, paddr, 0x1000000).is_err());
}

// ─────────────────────────────────────────────────────────────────────────────
// [3] Contract: validate_framebuffer
// ─────────────────────────────────────────────────────────────────────────────

/// إذا قبلت → pitch ≥ width * 4 (نطاق ضيق — يثبت منطق القاعدة)
#[kani::proof]
fn contract_framebuffer_pitch_covers_width() {
    let pitch: u32 = kani::any();
    let width: u32 = kani::any();
    let height: u32 = kani::any();
    // نطاق 4K كامل: width ≤ 3840, height ≤ 2160
    // (أشمل دقة عملية مدعومة في UEFI GOP)
    kani::assume(height <= 2160);
    kani::assume(width  <= 3840);
    kani::assume(pitch  <= 16384);  // max 3840 * 4 + padding
    // phys_base ثابت بعيد عن الكرنل لعزل إثبات الـ pitch
    let phys_base: u64 = 0x8000_0000;

    if validate_framebuffer(phys_base, pitch, width, height).is_ok() {
        assert!((pitch as u64) >= (width as u64) * 4);
        assert!(width > 0 && height > 0 && pitch > 0);
    }
}

/// إذا قبلت → لا تداخل مع الكرنل
/// pitch و height في نطاق واقعي، phys_base حر (32-bit)
/// width ثابت=1 لعزل منطق التداخل عن الـ pitch*height
#[kani::proof]
fn contract_framebuffer_accept_implies_no_overlap() {
    let phys_base: u64 = kani::any();
    let pitch: u32     = kani::any();
    let height: u32    = kani::any();
    // نطاق 4K: يغطي كل دقة حقيقية
    kani::assume(height    <= 2160);   // max 4K height
    kani::assume(pitch     <= 16384);  // max 4K pitch
    kani::assume(phys_base <= 0xFFFF_FFFF);
    let width: u32 = 4; // ≥ 1 لتجاوز فحص pitch≥width*4 مع pitch ≥ 16

    if validate_framebuffer(phys_base, pitch, width, height).is_ok() {
        assert!(phys_base != 0);
        assert!(phys_base % 4096 == 0);
        let fb_size = (pitch as u64).checked_mul(height as u64);
        assert!(fb_size.is_some());
        let fb_end = phys_base.checked_add(fb_size.unwrap());
        assert!(fb_end.is_some());
        assert!(fb_end.unwrap() <= KERNEL_AREA_START || phys_base >= KERNEL_AREA_END);
    }
}

/// FB يتداخل مع الكرنل → مرفوض (قيمة ثابتة)
#[kani::proof]
fn contract_framebuffer_rejects_kernel_overlap() {
    assert!(validate_framebuffer(0x100000, 4096, 1024, 768).is_err());
}

// ─────────────────────────────────────────────────────────────────────────────
// [4] Contract: validate_mmap_descriptor
// ─────────────────────────────────────────────────────────────────────────────

/// ∀ مدخلات (u64 حر بالكامل): إذا قبلت → القراءة داخل الـ buffer
#[kani::proof]
fn contract_mmap_descriptor_accept_implies_in_bounds() {
    let descriptor_size: u64 = kani::any();
    let offset:          u64 = kani::any();
    let buffer_size:     u64 = kani::any();
    // بلا assumes — u64 حر تماماً

    if validate_mmap_descriptor(descriptor_size, offset, buffer_size).is_ok() {
        assert!(descriptor_size >= EFI_DESCRIPTOR_MIN_SIZE);
        let end = offset.checked_add(descriptor_size);
        assert!(end.is_some() && end.unwrap() <= buffer_size);
    }
}

/// descriptor أصغر من 48 bytes (u64 حر): مرفوض دائماً
#[kani::proof]
fn contract_mmap_descriptor_rejects_small() {
    let size: u64 = kani::any();
    kani::assume(size < EFI_DESCRIPTOR_MIN_SIZE);
    assert!(validate_mmap_descriptor(size, 0, 65536).is_err());
}

// ─────────────────────────────────────────────────────────────────────────────
// [5] calc_ph_pos و ceil_div_4096
// ─────────────────────────────────────────────────────────────────────────────

/// calc_ph_pos: النتيجة ≥ ph_offset عند النجاح
#[kani::proof]
fn contract_calc_ph_pos_no_overflow() {
    let ph_offset:  u64   = kani::any();
    let index:      usize = kani::any();
    let ph_entsize: usize = kani::any();
    kani::assume(ph_entsize <= 4096);
    kani::assume(index      <= 65536);

    if let Ok(pos) = calc_ph_pos(ph_offset, index, ph_entsize) {
        assert!(pos >= ph_offset);
    }
}

/// ceil_div_4096: دقة الحساب
#[kani::proof]
fn contract_ceil_div_4096_correct() {
    let size: u64 = kani::any();
    kani::assume(size <= 0xFFFF_FFFF_F000u64);

    if let Ok(pages) = ceil_div_4096(size) {
        let covered = pages.saturating_mul(0x1000);
        assert!(covered >= size);
        assert!(covered <= size.saturating_add(0x1000));
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// [6] Virtual KASLR Window, Relocated Entry, Constant-Time Compare
// ─────────────────────────────────────────────────────────────────────────────

/// ∀ مدخلات حرة: إذا قبل validate_pie_virtual_window → النطاق محاذٍ، قانوني، وتحت KERNEL_KSTACK_BASE
#[kani::proof]
fn contract_virtual_kaslr_window_safe() {
    let vaddr_min:  u64 = kani::any();
    let vaddr_max:  u64 = kani::any();
    let virt_slide: u64 = kani::any();

    if let Ok((s, e)) = validate_pie_virtual_window(
        vaddr_min, vaddr_max, virt_slide, KERNEL_VIRT_BASE, KERNEL_DPM_BASE,
    ) {
        assert!(s >= KERNEL_DPM_BASE);
        assert!(s == KERNEL_VIRT_BASE + virt_slide);
        assert!(virt_slide % KASLR_ALIGN == 0);
        assert!(s < e);
        assert!(e <= KERNEL_KSTACK_BASE);
    }
}

/// ∀ إزاحة تدفع النهاية فوق KERNEL_KSTACK_BASE: مرفوض دائماً
#[kani::proof]
fn contract_virtual_kaslr_rejects_kstack_overlap() {
    let virt_slide: u64 = kani::any();
    let span:       u64 = kani::any();
    kani::assume(span > 0 && span <= 0x1000_0000); // ≤ 256MB
    let vaddr_min = KERNEL_VIRT_BASE;
    let vaddr_max = vaddr_min + span;
    kani::assume(virt_slide % KASLR_ALIGN == 0);
    kani::assume(vaddr_max.checked_add(virt_slide).map_or(true, |end| end > KERNEL_KSTACK_BASE));

    assert!(validate_pie_virtual_window(
        vaddr_min, vaddr_max, virt_slide, KERNEL_VIRT_BASE, KERNEL_DPM_BASE,
    ).is_err());
}

/// ∀ eff_entry (u64 حر): يقبل validate_pie_entry فقط داخل [eff_min, eff_max)
#[kani::proof]
fn contract_pie_entry_in_bounds() {
    let eff_entry: u64 = kani::any();
    let eff_min:   u64 = kani::any();
    let eff_max:   u64 = kani::any();

    match validate_pie_entry(eff_entry, eff_min, eff_max) {
        Ok(x) => {
            assert!(x == eff_entry);
            assert!(x >= eff_min && x < eff_max);
        }
        Err(_) => {
            assert!(eff_entry < eff_min || eff_entry >= eff_max);
        }
    }
}

/// ∀ مصفوفتي 32 بايت حرتين: ct_eq_32 يطابق المساواة التامة تماماً
#[kani::proof]
fn contract_ct_eq_32_correct() {
    let a: [u8; 32] = kani::any();
    let b: [u8; 32] = kani::any();
    let eq = ct_eq_32(&a, &b);
    assert!(eq == (a == b));
}
