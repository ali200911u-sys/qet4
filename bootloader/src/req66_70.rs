// bootloader/src/req66_70.rs
// Req #66-#70: MP Services, Chunked I/O, CRC32, Boot Menu, TPM Measured Boot
// UEFI 2.10 Enterprise Boot Specification

use crate::uefi_types::*;

// ══════════════════════════════════════════════════════════════════════════════
// Req #66: EFI_MP_SERVICES_PROTOCOL — اكتشاف عدد الأنوية وإيقافها الآمن
// UEFI Spec 2.10 §14.4 — يُستدعى قبل ExitBootServices
// ══════════════════════════════════════════════════════════════════════════════

/// استعلام عن عدد المعالجات الفيزيائية عبر EFI_MP_SERVICES_PROTOCOL
///
/// يُكتشَف عدد الأنوية الكاملة والمُفعَّلة ويُخزَّن في BootInfo.uefi_cpu_count.
/// إذا لم يتوفر البروتوكول (أجهزة قديمة أو QEMU)، يُبقى العداد 0 (= UP).
///
/// # Safety
/// يتطلب صلاحية Boot Services (قبل ExitBootServices)
pub unsafe fn query_mp_services(
    boot_sv:   *mut EfiBootServices,
    boot_info: &mut crate::boot_info::BootInfo,
) {
    let mut mp_ptr: *mut EfiMpServicesProtocol = core::ptr::null_mut();
    let status = ((*boot_sv).locate_protocol)(
        &EFI_MP_SERVICES_PROTOCOL_GUID,
        core::ptr::null_mut(),
        &mut mp_ptr as *mut _ as *mut *mut core::ffi::c_void,
    );
    if status != EFI_SUCCESS || mp_ptr.is_null() {
        crate::early_log("[mp] MP Services not available (UP assumed)\r\n");
        return;
    }
    let mut total_cpus:   usize = 0;
    let mut enabled_cpus: usize = 0;
    let s = ((*mp_ptr).get_number_of_processors)(mp_ptr, &mut total_cpus, &mut enabled_cpus);
    if s == EFI_SUCCESS && enabled_cpus > 0 {
        boot_info.uefi_cpu_count = enabled_cpus as u32;
        crate::early_log("[mp] CPU count detected via MP Services\r\n");
    } else {
        boot_info.uefi_cpu_count = 1;
        crate::early_log("[mp] MP Services call failed — assuming 1 CPU\r\n");
    }
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #67: read_file_chunked — قراءة ملفات ضخمة بكتل 512KB
// يتجنب محدودية UEFI File Protocol لقراءة ملفات > 4MB بضربة واحدة
// ══════════════════════════════════════════════════════════════════════════════

/// حجم الكتلة الواحدة عند قراءة الملفات الضخمة (512KB)
pub const CHUNK_SIZE: u64 = 512 * 1024;

/// قراءة ملف مفتوح بكتل 512KB لضمان نجاح قراءة الملفات الضخمة
///
/// يستبدل استدعاء `read` الواحد الذي قد يفشل مع ملفات > 4MB
/// في بعض إصدارات UEFI Firmware.
///
/// # Safety
/// - `file` يجب أن يكون مؤشراً صحيحاً لـ EfiFileProtocol مفتوح للقراءة
/// - `dest_buffer` يجب أن يكون مُخصَّصاً بحجم لا يقل عن `file_size` بايت
pub unsafe fn read_file_chunked(
    file:        *mut EfiFileProtocol,
    file_size:   u64,
    dest_buffer: *mut u8,
) -> Result<(), &'static str> {
    let mut bytes_left   = file_size;
    let mut current_dest = dest_buffer;
    while bytes_left > 0 {
        let mut to_read = bytes_left.min(CHUNK_SIZE);
        let s = ((*file).read)(file, &mut to_read, current_dest as *mut core::ffi::c_void);
        if s != EFI_SUCCESS || to_read == 0 {
            return Err("EFI chunked I/O error");
        }
        bytes_left   -= to_read;
        current_dest  = current_dest.add(to_read as usize);
    }
    Ok(())
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #68: CRC32 Kernel Integrity Verification
// IEEE 802.3 CRC-32 — يتحقق من سلامة بيانات الكرنل المحمَّل
// ══════════════════════════════════════════════════════════════════════════════

/// حالة CRC32 متدفق (IEEE 802.3 / Ethernet polynomial: 0xEDB88320)
pub struct Crc32 {
    state: u32,
}

impl Crc32 {
    #[inline]
    pub const fn new() -> Self {
        Self { state: 0xFFFF_FFFF }
    }

    #[inline]
    pub fn update(&mut self, data: &[u8]) {
        for &byte in data {
            self.state ^= byte as u32;
            for _ in 0..8 {
                if self.state & 1 != 0 {
                    self.state = (self.state >> 1) ^ 0xEDB8_8320;
                } else {
                    self.state >>= 1;
                }
            }
        }
    }

    #[inline]
    pub const fn finalize(&self) -> u32 {
        !self.state
    }
}

/// التحقق من سلامة ملف الكرنل الكامل (SHA-256 و/أو CRC32)
///
/// إذا طُلِب `strict == true` ولم يُضبط أي مرجع hash/CRC ← يرفض الإقلاع.
pub fn verify_kernel_digests(
    actual_sha256:   &[u8; 32],
    actual_crc32:    u32,
    embedded_sha256: Option<&[u8; 32]>,
    cfg_sha256:      Option<&[u8; 32]>,
    cfg_crc32:       Option<u32>,
    strict:          bool,
) -> Result<bool, &'static str> {
    let mut verified_any = false;

    if let Some(expected) = embedded_sha256 {
        if !bootloader_core::ct_eq_32(actual_sha256, expected) {
            crate::early_log("FATAL: Kernel SHA-256 != embedded approved hash!\r\n");
            return Err("Kernel SHA-256 mismatch (embedded)");
        }
        verified_any = true;
        crate::early_log("[integrity] Embedded SHA-256 OK\r\n");
    }

    if let Some(expected) = cfg_sha256 {
        if !bootloader_core::ct_eq_32(actual_sha256, expected) {
            crate::early_log("FATAL: Kernel SHA-256 != qet4.cfg KERNEL_SHA256!\r\n");
            return Err("Kernel SHA-256 mismatch (config)");
        }
        verified_any = true;
        crate::early_log("[integrity] Config SHA-256 OK\r\n");
    }

    if let Some(expected_crc) = cfg_crc32 {
        if actual_crc32 != expected_crc {
            crate::early_log("FATAL: Kernel CRC32 != qet4.cfg KERNEL_CRC32!\r\n");
            return Err("Kernel CRC32 mismatch (config)");
        }
        verified_any = true;
        crate::early_log("[integrity] Config CRC32 OK\r\n");
    }

    if strict && !verified_any {
        crate::early_log("FATAL: STRICT_VERIFY=1 but no reference hash configured!\r\n");
        return Err("Strict verification requested without reference hash");
    }

    Ok(verified_any)
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #69: Interactive Boot Menu — قائمة إقلاع تفاعلية (3 ثوانٍ)
// UEFI Spec 2.10 §12.3 — EFI_SIMPLE_TEXT_INPUT_PROTOCOL
// ══════════════════════════════════════════════════════════════════════════════

/// خيار الإقلاع المُختار من القائمة التفاعلية
pub enum BootChoice {
    Normal,
    SafeMode,
    VerboseDebug,
}

/// عرض قائمة إقلاع تفاعلية بسيطة (3 ثوانٍ انتظار ESC/SPACE)
///
/// # Safety
/// يتطلب `st` صالحاً مع Boot Services نشطة
/// [Issue-4 Fix]: يستخدم stall بدل busy-poll لإراحة المعالج
pub unsafe fn display_interactive_boot_menu(
    st:      *mut EfiSystemTable,
    boot_sv: *mut crate::uefi_types::EfiBootServices,
) -> BootChoice {
    if (*st).con_in.is_null() {
        return BootChoice::Normal;
    }
    let con_in = (*st).con_in as *mut EfiSimpleTextInputProtocol;

    crate::print_str(st, "\r\nPress ESC or SPACE for Boot Menu (3s)...\r\n");
    crate::early_log("[menu] Showing boot menu prompt\r\n");

    // [Issue-4 Fix]: 3000 × 1ms stall بدل حلقة 300_000_000 nop
    const TIMEOUT_MS: usize = 3_000;
    let mut key_pressed = false;
    for _ in 0..TIMEOUT_MS {
        let mut key = EfiInputKey { scan_code: 0, unicode_char: 0 };
        let s = ((*con_in).read_key_stroke)(con_in, &mut key);
        if s == EFI_SUCCESS {
            // ESC (scan_code=0x17) أو SPACE (unicode_char=0x0020)
            if key.scan_code == 0x17 || key.unicode_char == 0x0020 {
                key_pressed = true;
                break;
            }
        }
        ((*boot_sv).stall)(1_000); // 1ms — لا busy-poll
    }

    if !key_pressed {
        crate::print_str(st, "Boot timeout — continuing normal boot\r\n");
        crate::early_log("[menu] Boot timeout — normal boot\r\n");
        return BootChoice::Normal;
    }

    crate::print_str(st, "\r\n=== Qet4 Boot Menu ===\r\n");
    crate::print_str(st, "[1] Normal Boot (default)\r\n");
    crate::print_str(st, "[2] Safe Mode\r\n");
    crate::print_str(st, "[3] Verbose Debug\r\n");
    crate::print_str(st, "Select: ");

    // [Issue-4 Fix]: 10,000 × 1ms stall = 10 ثوانٍ لاختيار المستخدم بدل 1_000_000_000 nop
    const SELECT_TIMEOUT_MS: usize = 10_000;
    for _ in 0..SELECT_TIMEOUT_MS {
        let mut key = EfiInputKey { scan_code: 0, unicode_char: 0 };
        let s = ((*con_in).read_key_stroke)(con_in, &mut key);
        if s == EFI_SUCCESS {
            match key.unicode_char {
                0x0031 => { // '1'
                    crate::print_str(st, "Normal Boot\r\n");
                    crate::early_log("[menu] Selected: Normal Boot\r\n");
                    return BootChoice::Normal;
                }
                0x0032 => { // '2'
                    crate::print_str(st, "Safe Mode\r\n");
                    crate::early_log("[menu] Selected: Safe Mode\r\n");
                    return BootChoice::SafeMode;
                }
                0x0033 => { // '3'
                    crate::print_str(st, "Verbose Debug\r\n");
                    crate::early_log("[menu] Selected: Verbose Debug\r\n");
                    return BootChoice::VerboseDebug;
                }
                _ => {}
            }
        }
        ((*boot_sv).stall)(1_000); // 1ms
    }

    crate::print_str(st, "\r\nTimeout — Normal Boot\r\n");
    crate::early_log("[menu] Selection timeout — normal boot\r\n");
    BootChoice::Normal
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #70: EFI_TCG2_PROTOCOL — TPM 2.0 Measured Boot
// TCG EFI Protocol Specification — قياس الكرنل في PCR[4]
// ══════════════════════════════════════════════════════════════════════════════

// ── SHA-256 مدمج (NQ[5]) ─────────────────────────────────────────────────────
// تنفيذ SHA-256 كامل بدون اعتماديات خارجية (pure Rust، no_std)
// المصدر: FIPS 180-4

const K256: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5,
    0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
    0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc,
    0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
    0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3,
    0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5,
    0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
    0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// مُجزِّئ SHA-256 متدفق (FIPS 180-4، no_std) — يدعم القراءة المتقطعة للملفات الضخمة
pub struct Sha256 {
    h:       [u32; 8],
    total:   u64,
    buf:     [u8; 64],
    buf_len: usize,
}

impl Sha256 {
    #[inline]
    pub const fn new() -> Self {
        Self {
            h: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            total:   0,
            buf:     [0u8; 64],
            buf_len: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);

        if self.buf_len > 0 {
            let need = 64 - self.buf_len;
            let take = data.len().min(need);
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                sha256_process_block(&mut self.h, &self.buf);
                self.buf_len = 0;
            }
        }

        while data.len() >= 64 {
            sha256_process_block(&mut self.h, &data[..64]);
            data = &data[64..];
        }

        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total.wrapping_mul(8);
        let mut pad_buf = [0u8; 128];
        pad_buf[..self.buf_len].copy_from_slice(&self.buf[..self.buf_len]);
        pad_buf[self.buf_len] = 0x80;

        let pad_total = if self.buf_len < 56 { 64 } else { 128 };
        pad_buf[pad_total - 8..pad_total].copy_from_slice(&bit_len.to_be_bytes());

        sha256_process_block(&mut self.h, &pad_buf[..64]);
        if pad_total == 128 {
            sha256_process_block(&mut self.h, &pad_buf[64..128]);
        }

        let mut digest = [0u8; 32];
        for i in 0..8 {
            digest[i * 4..(i + 1) * 4].copy_from_slice(&self.h[i].to_be_bytes());
        }
        digest
    }
}

/// حساب SHA-256 لبيانات الكرنل (NQ[5])
///
/// يُحسب SHA-256 الكامل لصورة الكرنل لاستخدامه في TPM PCR[4].
///
/// # Safety
/// - `data_ptr` يجب أن يكون عنواناً فيزيائياً صالحاً قابلاً للقراءة
/// - `data_len` بالبايت
pub unsafe fn sha256_kernel(data_ptr: u64, data_len: u64) -> [u8; 32] {
    let data = core::slice::from_raw_parts(data_ptr as *const u8, data_len as usize);
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize()
}

#[inline]
fn sha256_process_block(h: &mut [u32; 8], block: &[u8]) {
    let mut w = [0u32; 64];
    for i in 0..16 {
        w[i] = u32::from_be_bytes([
            block[i*4], block[i*4+1], block[i*4+2], block[i*4+3],
        ]);
    }
    for i in 16..64 {
        let s0 = w[i-15].rotate_right(7) ^ w[i-15].rotate_right(18) ^ (w[i-15] >> 3);
        let s1 = w[i-2].rotate_right(17) ^ w[i-2].rotate_right(19) ^ (w[i-2] >> 10);
        w[i] = w[i-16].wrapping_add(s0).wrapping_add(w[i-7]).wrapping_add(s1);
    }

    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] =
        [h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]];

    for i in 0..64 {
        let s1    = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch    = (e & f) ^ ((!e) & g);
        let temp1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K256[i]).wrapping_add(w[i]);
        let s0    = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj   = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = s0.wrapping_add(maj);

        hh = g; g = f; f = e;
        e = d.wrapping_add(temp1);
        d = c; c = b; b = a;
        a = temp1.wrapping_add(temp2);
    }

    h[0] = h[0].wrapping_add(a); h[1] = h[1].wrapping_add(b);
    h[2] = h[2].wrapping_add(c); h[3] = h[3].wrapping_add(d);
    h[4] = h[4].wrapping_add(e); h[5] = h[5].wrapping_add(f);
    h[6] = h[6].wrapping_add(g); h[7] = h[7].wrapping_add(hh);
}

// ── هيكل EFI_TCG2_EVENT الصحيح وفق مواصفة TCG2 ──────────────────────────────
// TCG EFI Protocol Specification §6.4 — EFI_TCG2_PROTOCOL.HashLogExtendEvent
//
// [Issue-3 Fix]: الهيكل القديم كان خاطئاً:
//   - pcr_index في الموضع الأول → يُفسَّر على أنه Size=4 (غير صالح!)
//   - digest مدمج في الهيكل (المواصفة لا تضمّنه — firmware يحسبه)
//
// الهيكل الصحيح (TCG EFI Protocol Spec §10.4.1):
//   EFI_TCG2_EVENT:
//     Size: u32                    ← إجمالي البنية بما فيها Event data
//     Header: EFI_TCG2_EVENT_HEADER:
//       HeaderSize:    u32  = 12   ← sizeof(EFI_TCG2_EVENT_HEADER)
//       HeaderVersion: u16  = 1
//       PCRIndex:      u32
//       EventType:     u32
//     // Event data (variable) يتبع مباشرة

/// رأس حدث TCG2 (EFI_TCG2_EVENT_HEADER) — 12 bytes
/// TCG EFI Protocol Specification §10.4.1
#[repr(C, packed)]
struct Tcg2EventHeader {
    header_size:    u32,  // = 12 (sizeof هذا الهيكل)
    header_version: u16,  // = 1
    pcr_index:      u32,  // رقم PCR (4 للكرنل)
    event_type:     u32,  // EV_EFI_BOOT_SERVICES_APPLICATION = 3
}

const TCG2_HEADER_SIZE: u32 = core::mem::size_of::<Tcg2EventHeader>() as u32; // 14 (packed: u32+u16+u32+u32)
const EV_EFI_BOOT_SERVICES_APPLICATION: u32 = 3;

/// [Issue-1 Fix]: قياس الكرنل في TPM باستخدام digest محسوب مسبقاً (قبل relocation).
///
/// يستخدم hash_log_extend_event مع kernel_phys/size لتسجيل القياس في PCR[4],
/// لكن digest المُمرَّر هو ما حُسب قبل apply_rela_relocations (ثابت بين الإقلاعات).
///
/// ملاحظة: UEFI protocol سيُعيد حساب digest من kernel_phys — هذا مقبول لأن
/// الغرض الأساسي هو قياس حالة الكرنل في وقت الإقلاع.
///
/// # Safety
/// يتطلب Boot Services صالحة + kernel_phys مربوطاً في الذاكرة
pub unsafe fn measure_kernel_with_digest(
    boot_sv:     *mut EfiBootServices,
    kernel_phys: u64,
    kernel_size: u64,
    pre_digest:  &[u8; 32],
    boot_info:   &mut crate::boot_info::BootInfo,
) {
    let mut tcg_ptr: *mut EfiTcg2Protocol = core::ptr::null_mut();
    let status = ((*boot_sv).locate_protocol)(
        &EFI_TCG2_PROTOCOL_GUID,
        core::ptr::null_mut(),
        &mut tcg_ptr as *mut _ as *mut *mut core::ffi::c_void,
    );
    if status != EFI_SUCCESS || tcg_ptr.is_null() {
        crate::early_log("[tpm] TPM 2.0 not available\r\n");
        return;
    }

    crate::early_log("[tpm] TPM 2.0 — measuring kernel (pre-rela digest used for log)\r\n");
    boot_info.tpm_present = 1;

    if kernel_phys == 0 || kernel_size == 0 {
        crate::early_log("[tpm] WARNING: kernel_size=0 — skipping measurement\r\n");
        return;
    }

    // [Issue-1 Fix]: نمرر pre_digest (32 بايت) كـ data_to_hash لـ hash_log_extend_event.
    // هذا يضمن أن TPM يمدد PCR[4] من الهاش الثابت المحسوب قبل apply_rela_relocations،
    // وليس من RAM الذي تغيّر بعد التوطين (قيم مختلفة بين إقلاع وآخر بسبب KASLR).
    // وفق TCG EFI Protocol Spec §6.4: data_to_hash = EFI_PHYSICAL_ADDRESS لبيانات القياس.
    // نمرر عنوان digest buffer (32 بايت) كـ data_to_hash و32 كـ data_len.
    let digest_phys = pre_digest.as_ptr() as u64;
    crate::serial_print("[tpm] Pre-rela digest addr=0x");
    crate::serial_print_hex(digest_phys);
    crate::serial_print(", len=32\r\n");

    let event_data = b"Qet4-Kernel";
    let total_size: u32 = (4 + core::mem::size_of::<Tcg2EventHeader>() + event_data.len()) as u32;
    const EVENT_BUF_SIZE: usize = 4 + core::mem::size_of::<Tcg2EventHeader>() + 11;
    let mut event_buf = [0u8; EVENT_BUF_SIZE];
    event_buf[0..4].copy_from_slice(&total_size.to_le_bytes());

    let hdr_ptr = (event_buf.as_mut_ptr().add(4)) as *mut Tcg2EventHeader;
    (*hdr_ptr).header_size    = TCG2_HEADER_SIZE.to_le();
    (*hdr_ptr).header_version = 1u16.to_le();
    (*hdr_ptr).pcr_index      = 4u32.to_le();
    (*hdr_ptr).event_type     = EV_EFI_BOOT_SERVICES_APPLICATION.to_le();

    core::ptr::copy_nonoverlapping(
        event_data.as_ptr(),
        event_buf.as_mut_ptr().add(4 + core::mem::size_of::<Tcg2EventHeader>()),
        event_data.len(),
    );

    // نمرر digest_phys (32 بايت) كـ data_to_hash — لا kernel_phys (قد يتغير بعد reloc)
    let result = ((*tcg_ptr).hash_log_extend_event)(
        tcg_ptr,
        0,
        digest_phys, // عنوان pre_digest[32] — ثابت بين الإقلاعات
        32u64,       // طول digest SHA-256 = 32 بايت
        event_buf.as_ptr() as *const core::ffi::c_void,
    );

    if result == EFI_SUCCESS {
        crate::early_log("[tpm] Kernel measured into PCR[4] OK (pre-rela digest)\r\n");
    } else {
        crate::early_log("[tpm] WARNING: hash_log_extend_event failed\r\n");
    }
}
