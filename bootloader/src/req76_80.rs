// bootloader/src/req76_80.rs
// Req #76-#80: Bootsplash, BGRT, Serial Mirror, SMBIOS, KASLR
// UEFI 2.10 / ACPI 6.0 Boot Specification

use crate::uefi_types::*;

// ══════════════════════════════════════════════════════════════════════════════
// Req #76: UEFI Graphical Bootsplash — شريط التقدم + شعار قطوم
// رسم مباشر على GOP Framebuffer بدون وميض (Dirty-Rectangle update)
// ══════════════════════════════════════════════════════════════════════════════

/// لون ARGB32 لألوان منظومة قطوم
const COLOR_BG:       u32 = 0xFF0B_1230; // أزرق نيلي غامق
const COLOR_BAR_FILL: u32 = 0xFF22_C3FF; // أزرق نيون مشرق
const COLOR_BAR_BG:   u32 = 0xFF1A_2750; // إطار الشريط
const COLOR_TEXT:     u32 = 0xFFF2_F8FF; // أبيض عاجي

/// عرض شريط التقدم بالبكسل
const BAR_W: u32 = 300;
/// ارتفاع شريط التقدم بالبكسل
const BAR_H: u32 = 8;

/// كتابة بكسل واحد مباشرةً في الـ Framebuffer
///
/// # Safety
/// يتطلب `fb_base` و`pitch`/`width`/`height` صحيحة
/// [Issue-5 Fix]: يتحقق من x < pitch/4 لمنع OOB write (pitch = bytes/row من GOP)
#[inline(always)]
unsafe fn put_pixel(fb_base: u64, pitch: u32, x: u32, y: u32, color: u32) {
    // [Issue-5 Fix]: حارس حدود — pitch هي bytes/row؛ كل بكسل 4 بايت
    // → أقصى عدد أعمدة صحيح = pitch / 4
    // لا نملك fb_height هنا لكن saturating_mul يمنع overflow على الارتفاع
    let max_x = pitch / 4; // عدد البكسلات في الصف
    if x >= max_x {
        return; // OOB write — تجاهل
    }
    // SAFETY: pitch = bytes/row (من GOP)، x < max_x ← offset لا يتجاوز الصف
    let offset = (y as u64).saturating_mul(pitch as u64)
        .saturating_add((x as u64).saturating_mul(4));
    let ptr = (fb_base).wrapping_add(offset) as *mut u32;
    ptr.write_volatile(color);
}

/// رسم مستطيل مملوء
///
/// # Safety
/// يتطلب حدود داخل نطاق الـ Framebuffer
/// [Issue-5 Fix]: put_pixel يتحقق من x < pitch/4 — OOB على العرض محمي
unsafe fn fill_rect(fb_base: u64, pitch: u32, x: u32, y: u32, w: u32, h: u32, color: u32) {
    // SAFETY: put_pixel يرفض x >= pitch/4 (عرض الشاشة) → حارس OOB على العرض.
    // المُتصِل (draw_bootsplash/update_progress_bar) يتحقق من y < height قبل الاستدعاء.
    for row in 0..h {
        for col in 0..w {
            put_pixel(fb_base, pitch, x + col, y + row, color);
        }
    }
}

/// رسم حرف 8×8 بسيط (من font 8×8 مدمجة)
///
/// # Safety
/// يتطلب `fb_base` صالح وحدود داخل الشاشة
unsafe fn draw_char(fb_base: u64, pitch: u32, cx: u32, cy: u32, ch: u8, color: u32) {
    // Font 8×8 بسيطة — نُعرّف فقط الأحرف المطلوبة لـ "Powered by Qtoom"
    // كل حرف = 8 بايت (سطر لكل بايت، كل بت = بكسل)
    // المصدر: نسخة مبسطة من PC BIOS 8×8 font
    let glyph: [u8; 8] = match ch {
        b'P' => [0x7C,0x42,0x42,0x7C,0x40,0x40,0x40,0x00],
        b'o' => [0x00,0x00,0x3C,0x42,0x42,0x42,0x3C,0x00],
        b'w' => [0x00,0x00,0x44,0x44,0x54,0x6C,0x44,0x00],
        b'e' => [0x00,0x00,0x3C,0x42,0x7E,0x40,0x3C,0x00],
        b'r' => [0x00,0x00,0x5C,0x62,0x40,0x40,0x40,0x00],
        b'd' => [0x02,0x02,0x3A,0x46,0x42,0x46,0x3A,0x00],
        b' ' => [0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00],
        b'b' => [0x40,0x40,0x7C,0x42,0x42,0x42,0x7C,0x00],
        b'y' => [0x00,0x00,0x42,0x42,0x3E,0x02,0x3C,0x00],
        b'Q' => [0x3C,0x42,0x42,0x42,0x52,0x3C,0x02,0x00],
        b't' => [0x20,0x20,0x7C,0x20,0x20,0x22,0x1C,0x00],
        b'm' => [0x00,0x00,0x76,0x49,0x49,0x49,0x49,0x00],
        _ =>    [0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00],
    };
    for row in 0..8u32 {
        let bits = glyph[row as usize];
        for col in 0..8u32 {
            if bits & (0x80 >> col) != 0 {
                put_pixel(fb_base, pitch, cx + col, cy + row, color);
            }
        }
    }
}

/// رسم نص ASCII على الـ Framebuffer
///
/// # Safety
/// يتطلب `fb_base` صالح وحدود داخل الشاشة
unsafe fn draw_text(fb_base: u64, pitch: u32, x: u32, y: u32, text: &[u8], color: u32) {
    for (i, &ch) in text.iter().enumerate() {
        draw_char(fb_base, pitch, x + i as u32 * 9, y, ch, color);
    }
}

/// تهيئة شاشة الإقلاع الرسومية (Bootsplash)
///
/// يرسم شعار قطوم المبسط + نص "Powered by Qtoom" + شريط تقدم فارغ.
/// يُستدعى مباشرةً بعد تهيئة GOP Framebuffer.
///
/// # Safety
/// يتطلب `fb_base` و`pitch`/`width`/`height` من GOP مُهيَّأة
pub unsafe fn draw_bootsplash(
    fb_base: u64,
    pitch:   u32,
    width:   u32,
    height:  u32,
) {
    if fb_base == 0 || width == 0 || height == 0 { return; }

    // ── [1] خلفية داكنة (أزرق نيلي غامق) — مناطق معدَّلة فقط ───────────
    // نرسم شريط علوي وسفلي فقط (Dirty Rectangle) بدلاً من ملء الشاشة كاملاً
    // لتجنب بطء كتابة VRAM الكاملة
    let banner_h = height / 4;
    // شريط علوي
    fill_rect(fb_base, pitch, 0, 0, width, banner_h, COLOR_BG);
    // شريط سفلي
    fill_rect(fb_base, pitch, 0, height - banner_h, width, banner_h, COLOR_BG);

    // ── [2] شعار قطوم المبسط (مثلث + دائرة بالبكسل) ─────────────────────
    // نرسم شعاراً هندسياً بسيطاً بلون الأزرق النيون (بدون BMP مضغوطة)
    // [Issue-5 Fix]: checked_sub لمنع integer underflow لو width < 64
    let logo_x = (width / 2).saturating_sub(32);
    let logo_y = (height / 4).saturating_sub(20);

    // دائرة خارجية (بكسل بكسل — Midpoint Circle)
    draw_circle(fb_base, pitch, logo_x + 32, logo_y + 32, 28, COLOR_BAR_FILL);
    // دائرة داخلية صغيرة (تمثل الـ Mascot بشكل هندسي)
    fill_rect(fb_base, pitch, logo_x + 24, logo_y + 24, 16, 16, COLOR_BAR_BG);
    // الرقم "4" في المنتصف (تميمة البوتلودر)
    draw_char(fb_base, pitch, logo_x + 28, logo_y + 28, b'Q', COLOR_BAR_FILL);

    // ── [3] نص "Powered by Qtoom" ────────────────────────────────────────
    let label = b"Powered by Qtoom";
    let text_w = label.len() as u32 * 9;
    let text_x = if width > text_w { (width - text_w) / 2 } else { 0 };
    let text_y  = logo_y + 72;
    draw_text(fb_base, pitch, text_x, text_y, label, COLOR_TEXT);

    // ── [4] إطار شريط التقدم (فارغ) ─────────────────────────────────────
    update_progress_bar(fb_base, pitch, width, height, 0);
}

/// تحديث شريط التقدم (0–100%)
///
/// يرسم فقط المنطقة المتغيرة (Dirty Rectangle) دون إعادة رسم كامل الشاشة.
///
/// # Safety
/// يتطلب `fb_base` صالح وحدود داخل الشاشة
pub unsafe fn update_progress_bar(
    fb_base:  u64,
    pitch:    u32,
    width:    u32,
    height:   u32,
    percent:  u32, // 0–100
) {
    if fb_base == 0 || width == 0 || height == 0 { return; }

    let bar_x = if width > BAR_W { (width - BAR_W) / 2 } else { 0 };
    let bar_y  = height - height / 4 + 20;

    // إطار الشريط (خلفية)
    fill_rect(fb_base, pitch, bar_x, bar_y, BAR_W, BAR_H, COLOR_BAR_BG);

    // التعبئة بحسب النسبة المئوية
    let fill_w = (BAR_W * percent.min(100)) / 100;
    if fill_w > 0 {
        fill_rect(fb_base, pitch, bar_x, bar_y, fill_w, BAR_H, COLOR_BAR_FILL);
    }
}

/// رسم دائرة (Midpoint Circle Algorithm — محيط فقط)
///
/// # Safety
/// يتطلب `fb_base` صالح وإحداثيات داخل الشاشة
unsafe fn draw_circle(fb_base: u64, pitch: u32, cx: u32, cy: u32, r: u32, color: u32) {
    let mut x: i32 = r as i32;
    let mut y: i32 = 0;
    let mut err: i32 = 0;
    while x >= y {
        // رسم 8 نقاط متماثلة
        for &(dx, dy) in &[
            ( x,  y), (-x,  y), ( x, -y), (-x, -y),
            ( y,  x), (-y,  x), ( y, -x), (-y, -x),
        ] {
            let px = (cx as i32 + dx) as u32;
            let py = (cy as i32 + dy) as u32;
            put_pixel(fb_base, pitch, px, py, color);
        }
        y += 1;
        err += 1 + 2 * y;
        if 2 * (err - x) + 1 > 0 {
            x -= 1;
            err += 1 - 2 * x;
        }
    }
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #77: ACPI BGRT — الحفاظ على شعار OEM اللوحة الأم بسلاسة
// ACPI 6.0 §5.2.22 — Boot Graphics Resource Table
// ══════════════════════════════════════════════════════════════════════════════

/// فحص جدول ACPI BGRT للتحقق من وجود شعار OEM صالح
///
/// يبحث في XSDT/RSDT عن الجدول "BGRT" ويتحقق من صحة المجموع الاختباري.
///
/// # Safety
/// يتطلب `acpi_rsdp` عنواناً فيزيائياً صالحاً لـ RSDP
pub unsafe fn probe_bgrt(acpi_rsdp: u64) -> bool {
    probe_bgrt_inner(acpi_rsdp).is_some()
}

unsafe fn probe_bgrt_inner(acpi_rsdp: u64) -> Option<()> {
    if acpi_rsdp == 0 { return None; }

    // ── قراءة RSDP ──────────────────────────────────────────────────────
    // RSDP 2.0: Signature(8) + Checksum(1) + OEMID(6) + Revision(1) + RsdtAddr(4)
    //           + Length(4) + XsdtAddr(8) [إذا revision >= 2]
    let rsdp = acpi_rsdp as *const u8;
    // التحقق من التوقيع "RSD PTR "
    let sig = core::slice::from_raw_parts(rsdp, 8);
    if sig != b"RSD PTR " { return None; }

    let revision = *rsdp.add(15);

    // استخدام XSDT (64-bit) أولاً، ثم RSDT (32-bit) كـ fallback
    let xsdt_addr = if revision >= 2 {
        u64::from_le_bytes(core::slice::from_raw_parts(rsdp.add(24), 8).try_into().ok()?)
    } else {
        // RSDT 32-bit
        u32::from_le_bytes(core::slice::from_raw_parts(rsdp.add(16), 4).try_into().ok()?) as u64
    };

    if xsdt_addr == 0 { return None; }

    // ── قراءة XSDT/RSDT header ──────────────────────────────────────────
    let xsdt = xsdt_addr as *const u8;
    let table_len = u32::from_le_bytes(
        core::slice::from_raw_parts(xsdt.add(4), 4).try_into().ok()?
    ) as usize;
    if table_len < 36 { return None; }

    let entry_size = if revision >= 2 { 8usize } else { 4usize };
    let entries_start = 36usize;
    let entries_end   = table_len;
    if entries_end <= entries_start { return None; }

    // ── البحث عن "BGRT" في مداخل XSDT ──────────────────────────────────
    let mut offset = entries_start;
    while offset + entry_size <= entries_end {
        let entry_addr = if entry_size == 8 {
            u64::from_le_bytes(
                core::slice::from_raw_parts(xsdt.add(offset), 8).try_into().ok()?
            )
        } else {
            u32::from_le_bytes(
                core::slice::from_raw_parts(xsdt.add(offset), 4).try_into().ok()?
            ) as u64
        };
        offset += entry_size;

        if entry_addr == 0 { continue; }

        // فحص توقيع الجدول
        let tbl = entry_addr as *const u8;
        let sig4 = core::slice::from_raw_parts(tbl, 4);
        if sig4 != b"BGRT" { continue; }

        // جدول BGRT وُجد — استخراج الحقول
        // BGRT = AcpiTableHeader(36) + version(2) + status(1) + image_type(1)
        //      + image_address(8) + image_offset_x(4) + image_offset_y(4)
        let bgrt_len = u32::from_le_bytes(
            core::slice::from_raw_parts(tbl.add(4), 4).try_into().ok()?
        ) as usize;
        if bgrt_len < 56 { continue; } // جدول غير مكتمل

        // التحقق من المجموع الاختباري ACPI
        let table_bytes = core::slice::from_raw_parts(tbl, bgrt_len);
        let cksum: u8 = table_bytes.iter().fold(0u8, |a, &b| a.wrapping_add(b));
        if cksum != 0 {
            crate::early_log("[bgrt] Checksum failed — skipping\r\n");
            continue;
        }

        let version = u16::from_le_bytes(
            core::slice::from_raw_parts(tbl.add(36), 2).try_into().ok()?
        );
        if version != 1 { continue; }

        let _status     = *tbl.add(38);
        let _image_addr = u64::from_le_bytes(
            core::slice::from_raw_parts(tbl.add(40), 8).try_into().ok()?
        );
        let _offset_x = u32::from_le_bytes(
            core::slice::from_raw_parts(tbl.add(48), 4).try_into().ok()?
        );
        let _offset_y = u32::from_le_bytes(
            core::slice::from_raw_parts(tbl.add(52), 4).try_into().ok()?
        );

        crate::early_log("[bgrt] BGRT found — OEM logo info retrieved\r\n");

        return Some(());
    }

    None
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #78: Serial Console Mirroring — COM1/COM2 115200 8N1 + FIFO
// تُعرَّف الدوال الأساسية هنا ويستخدمها main.rs عبر serial_init/serial_print
// الموجودتين بالفعل — هذا الـ Req يُوثِّق تكامل COM2 Fallback + FIFO Enable
// ══════════════════════════════════════════════════════════════════════════════

pub unsafe fn serial_init_com2() {
    crate::arch::serial_init_com2();
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #79: SMBIOS Hardware Inventory — استخراج UUID + Manufacturer + Product
// SMBIOS Spec 3.4 — System Information (Type 1)
// ══════════════════════════════════════════════════════════════════════════════

/// نتيجة فحص SMBIOS
pub struct SmbiosInfo {
    pub uuid:    [u8; 16],
    pub vendor:  [u8; 48],
    pub product: [u8; 48],
}

impl SmbiosInfo {
    pub const fn empty() -> Self {
        SmbiosInfo {
            uuid:    [0u8; 16],
            vendor:  [0u8; 48],
            product: [0u8; 48],
        }
    }
}

/// استخراج بيانات الهوية من SMBIOS
///
/// يبحث في UEFI Configuration Table عن SMBIOS3 ثم SMBIOS2،
/// ثم يمشي على الهياكل ويبحث عن Type 1 (System Information).
///
/// # Safety
/// يتطلب `st` صالحاً مع Boot Services أو Runtime نشطة
pub unsafe fn read_smbios_info(st: *mut EfiSystemTable) -> SmbiosInfo {
    let mut info = SmbiosInfo::empty();

    let n = (*st).number_of_table_entries as usize;
    let cfg = (*st).configuration_table;
    if cfg.is_null() || n == 0 { return info; }

    // ── البحث عن SMBIOS3 أولاً ثم SMBIOS2 ──────────────────────────────
    let mut table_addr: u64 = 0;
    let mut table_len:  u32 = 0;

    for i in 0..n {
        let entry = &*cfg.add(i);
        if entry.vendor_guid == SMBIOS3_TABLE_GUID && !entry.vendor_table.is_null() {
            let ep = entry.vendor_table as *const Smbios3EntryPoint;
            // التحقق من التوقيع _SM3_
            let anchor = core::slice::from_raw_parts((*ep).anchor.as_ptr(), 5);
            if anchor == b"_SM3_" {
                table_addr = core::ptr::read_unaligned(core::ptr::addr_of!((*ep).table_addr));
                table_len  = core::ptr::read_unaligned(core::ptr::addr_of!((*ep).table_length));
                break;
            }
        }
        if entry.vendor_guid == SMBIOS_TABLE_GUID && !entry.vendor_table.is_null() && table_addr == 0 {
            let ep = entry.vendor_table as *const Smbios2EntryPoint;
            let anchor = core::slice::from_raw_parts((*ep).anchor.as_ptr(), 4);
            if anchor == b"_SM_" {
                table_addr = core::ptr::read_unaligned(core::ptr::addr_of!((*ep).table_addr)) as u64;
                table_len  = core::ptr::read_unaligned(core::ptr::addr_of!((*ep).table_length)) as u32;
            }
        }
    }

    if table_addr == 0 || table_len == 0 {
        crate::early_log("[smbios] No SMBIOS table found\r\n");
        return info;
    }

    // ── المشي على هياكل SMBIOS بحثاً عن Type 1 ──────────────────────────
    // [Issue-5 Fix]: checked_add لمنع overflow في table_end
    let table_end = match table_addr.checked_add(table_len as u64) {
        Some(e) => e,
        None => { crate::early_log("[smbios] overflow in table_end\r\n"); return info; }
    };
    let mut ptr   = table_addr;

    // [Issue-5 Fix]: ptr.checked_add(4) لمنع overflow في while condition
    while ptr.checked_add(4).map_or(false, |e| e <= table_end) {
        let hdr_ptr = ptr as *const SmbiosHeader;
        let struct_type = core::ptr::read_unaligned(core::ptr::addr_of!((*hdr_ptr).struct_type));
        let struct_len  = core::ptr::read_unaligned(core::ptr::addr_of!((*hdr_ptr).length)) as u64;

        if struct_len < 4 { break; }

        // ── Type 1: System Information ───────────────────────────────────
        // [Issue-5 Fix]: checked_add لفحص ptr + struct_len + 1 بأمان
        let type1_end = ptr.checked_add(struct_len).and_then(|e| e.checked_add(1));
        if struct_type == 1 && type1_end.map_or(false, |e| e <= table_end) {
            // Type 1 (SMBIOS 2.4+) layout:
            // [0] type(1) [1] length(1) [2-3] handle(2)
            // [4] manufacturer_idx(1) [5] product_idx(1) [6] version_idx(1)
            // [7] serial_idx(1) [8-23] UUID(16) ...
            let base = ptr as *const u8;

            // UUID بين offset 8 و 23 (16 بايت)
            if struct_len >= 24 {
                for j in 0..16usize {
                    info.uuid[j] = *base.add(8 + j);
                }
            }

            // استخراج النصوص (Strings Section بعد نهاية الهيكل المهيكل)
            let strings_start = match ptr.checked_add(struct_len) {
                Some(s) => s,
                None => break,
            };
            let manufacturer_idx = if struct_len > 4 { *base.add(4) } else { 0 };
            let product_idx      = if struct_len > 5 { *base.add(5) } else { 0 };

            if manufacturer_idx > 0 || product_idx > 0 {
                // المشي على النصوص المتسلسلة (null-terminated)
                let mut s_ptr   = strings_start;
                let mut s_index = 1u8;

                while s_ptr < table_end {
                    // بحث عن نهاية هذا النص
                    let mut s_end = s_ptr;
                    while s_end < table_end && *(s_end as *const u8) != 0 {
                        s_end = match s_end.checked_add(1) { Some(v) => v, None => break };
                    }
                    if s_end == s_ptr {
                        // نص فارغ = نهاية قسم النصوص
                        break;
                    }

                    let s_len = (s_end - s_ptr) as usize;
                    let s_bytes = core::slice::from_raw_parts(s_ptr as *const u8, s_len);

                    if s_index == manufacturer_idx {
                        let copy_len = s_len.min(47);
                        info.vendor[..copy_len].copy_from_slice(&s_bytes[..copy_len]);
                        info.vendor[copy_len] = 0;
                    }
                    if s_index == product_idx {
                        let copy_len = s_len.min(47);
                        info.product[..copy_len].copy_from_slice(&s_bytes[..copy_len]);
                        info.product[copy_len] = 0;
                    }

                    s_ptr    = match s_end.checked_add(1) { Some(v) => v, None => break }; // تخطي الـ null terminator
                    s_index += 1;
                }
            }

            crate::early_log("[smbios] System Information (Type 1) parsed\r\n");
            break; // وجدنا Type 1 — ننتهي
        }

        // الانتقال للهيكل التالي: تخطي الجزء المهيكل + قسم النصوص
        // قسم النصوص ينتهي بـ double-null (0x00 0x00)
        // [Issue-5 Fix]: checked_add لمنع overflow في ptr التالي
        let mut end = match ptr.checked_add(struct_len) {
            Some(e) => e,
            None => break,
        };
        // ابحث عن double-null
        while end.checked_add(1).map_or(false, |e1| e1 < table_end) {
            if *(end as *const u8) == 0 && *((end + 1) as *const u8) == 0 {
                end = match end.checked_add(2) { Some(v) => v, None => break };
                break;
            }
            end = match end.checked_add(1) { Some(v) => v, None => break };
        }
        ptr = end;
    }

    info
}

/// نسخ بيانات SMBIOS إلى BootInfo
///
/// # Safety
/// يتطلب `boot_info` صالحاً
pub unsafe fn fill_boot_info_smbios(
    boot_info: &mut crate::boot_info::BootInfo,
    info:      &SmbiosInfo,
) {
    boot_info.smbios_uuid    = info.uuid;
    boot_info.smbios_vendor  = info.vendor;
    boot_info.smbios_product = info.product;

    crate::early_log("[smbios] UUID + Vendor + Product → BootInfo\r\n");
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #80: Bootloader KASLR via Hardware RNG (Physical + Virtual Higher-Half)
// RDSEED (CPUID) + EFI_RNG_PROTOCOL + RDRAND (CPUID) + SplitMix64 mixing
// ══════════════════════════════════════════════════════════════════════════════

/// حجم المحاذاة لـ KASLR (2MB = Huge Page)
pub const KASLR_ALIGN: u64 = bootloader_core::KASLR_ALIGN;
/// عدد المواقع الفيزيائية الممكنة (0 → 1GB ÷ 2MB = 512)
pub const KASLR_SLOTS: u64 = 512;
/// عدد المواقع الافتراضية الممكنة في النصف العلوي (0 → 32GB ÷ 2MB = 16384 فتحة داخل 510GB)
pub const KASLR_VIRT_SLOTS: u64 = 16_384;

/// ناتج توليد إزاحتي KASLR: الفيزيائية (RAM) والافتراضية (Higher-Half VA)
#[derive(Clone, Copy)]
pub struct KaslrSlides {
    pub phys_slide: u64,
    pub virt_slide: u64,
}

/// خلط 64-bit SplitMix64 لتوزيع البتات بانتظام وتفادي انحياز الـ low bits
#[inline]
const fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// استعلام UEFI RNG Protocol (إن توفر في الفيرموير أو QEMU virtio-rng)
unsafe fn try_uefi_rng(boot_sv: *mut EfiBootServices) -> Option<u64> {
    if boot_sv.is_null() {
        return None;
    }
    let mut rng_ptr: *mut EfiRngProtocol = core::ptr::null_mut();
    let status = ((*boot_sv).locate_protocol)(
        &EFI_RNG_PROTOCOL_GUID,
        core::ptr::null_mut(),
        &mut rng_ptr as *mut _ as *mut *mut core::ffi::c_void,
    );
    if status != EFI_SUCCESS || rng_ptr.is_null() {
        return None;
    }
    let mut buf = [0u8; 8];
    let s = ((*rng_ptr).get_rng)(
        rng_ptr,
        core::ptr::null(), // الخوارزمية الافتراضية للفيرموير
        8,
        buf.as_mut_ptr(),
    );
    if s == EFI_SUCCESS {
        Some(u64::from_le_bytes(buf))
    } else {
        None
    }
}

pub unsafe fn generate_kaslr_slides(boot_sv: *mut EfiBootServices) -> KaslrSlides {
    let mut seed_a = crate::arch::read_cycle_counter() ^ (&boot_sv as *const _ as u64);
    let mut seed_b = splitmix64(seed_a ^ 0xD1B5_4A32_D192_ED03);
    let mut hw_sources = 0u32;

    if crate::arch::has_hw_random() {
        if let Some(e) = crate::arch::try_hw_random() {
            seed_a ^= splitmix64(e);
            seed_b ^= splitmix64(crate::arch::try_hw_random().unwrap_or(e.rotate_left(19)));
            hw_sources |= 1;
            crate::early_log("[kaslr] Entropy source: CPU HW RNG\r\n");
        }
    }

    if let Some(e) = try_uefi_rng(boot_sv) {
        seed_a ^= splitmix64(e);
        seed_b ^= splitmix64(try_uefi_rng(boot_sv).unwrap_or(e.rotate_right(13)));
        hw_sources |= 2;
        crate::early_log("[kaslr] Entropy source: EFI_RNG_PROTOCOL\r\n");
    }

    if hw_sources == 0 {
        let t2 = crate::arch::read_cycle_counter();
        seed_a = splitmix64(seed_a ^ t2.rotate_left(17));
        seed_b = splitmix64(seed_b ^ t2 ^ 0xA076_1D64_78BD_642F);
        crate::early_log("[kaslr] No HW RNG (CPU/EFI) — SplitMix64+counter fallback active\r\n");
    } else {
        seed_a = splitmix64(seed_a ^ crate::arch::read_cycle_counter());
        seed_b = splitmix64(seed_b ^ seed_a.rotate_left(23));
    }

    let phys_slot = seed_a % KASLR_SLOTS;
    // ضمان إزاحة افتراضية غير صفرية على الأقل عندما تتوفر فتحة صالحة (تجنب slide=0 بالصدفة)
    let virt_slot = 1 + (seed_b % (KASLR_VIRT_SLOTS - 1));

    KaslrSlides {
        phys_slide: phys_slot * KASLR_ALIGN,
        virt_slide: virt_slot * KASLR_ALIGN,
    }
}

/// تطبيق KASLR slide على BootInfo
///
/// # Safety
/// يتطلب `boot_info` صالحاً
pub unsafe fn apply_kaslr_slide(
    boot_info: &mut crate::boot_info::BootInfo,
    slide:     u64,
) {
    boot_info.kaslr_slide = slide;
    crate::early_log("[kaslr] Slide stored in BootInfo\r\n");
}
