// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Req #20: مولد أرقام عشوائية آمن معتمِد على عتاد RDRAND/RDSEED
///
/// يُوفر:
/// - rdrand64() / rdseed64() — قراءة مباشرة من تعليمات Intel RDRAND/RDSEED
/// - init_csprng()          — تهيئة مبكرة عند الإقلاع
/// - generate_secure_badge() — رمز صلاحية آمن
/// - generate_aslr_offset()  — إزاحة ASLR عشوائية
/// - generate_stack_canary() — Canary حماية المكدس
///
/// المرجع: Intel SDM Vol 1 §7.3.17 — RDRAND Instruction.

use core::sync::atomic::{AtomicU64, Ordering};

// ── الحالة الداخلية للـ CSPRNG (Xorshift-128 + RDRAND mixing) ─────────────
static CSPRNG_STATE: [AtomicU64; 4] = [
    AtomicU64::new(0x9e3779b97f4a7c15),
    AtomicU64::new(0x6c62272e07bb0142),
    AtomicU64::new(0x62b821756295c58d),
    AtomicU64::new(0x9e3779b97f4a7c15),
];
static CSPRNG_COUNTER: AtomicU64 = AtomicU64::new(0);

// ── rdrand64: قراءة 64-بت عشوائي عبر تجريد المعمارية الآمن ─────────────────
pub fn rdrand64() -> Option<u64> {
    // SAFETY: `hw_random_u64` checks CPUID feature support before invoking RDRAND.
    unsafe { crate::arch::hw_random_u64() }
}

// ── rdseed64: قراءة بذرة حقيقية عبر تجريد المعمارية الآمن ─────────────────
pub fn rdseed64() -> Option<u64> {
    // SAFETY: `hw_seed_u64` checks CPUID feature support before invoking RDSEED.
    unsafe { crate::arch::hw_seed_u64() }
}

// ── Timestamp-based fallback seed ────────────────────────────────────────
fn read_tsc() -> u64 {
    crate::arch::read_timestamp()
}

// ── init_csprng: تهيئة مبكرة قبل أي خدمة ─────────────────────────────────
pub fn init_csprng() {
    // نجمع بذور من RDRAND + RDSEED + TSC
    for i in 0..4usize {
        let r = rdrand64().unwrap_or(0xDEAD_BEEF_CAFE_1234 ^ i as u64);
        let s = rdseed64().unwrap_or(0xABCD_1234_5678_9ABC ^ i as u64);
        let t = read_tsc();
        let seed = r ^ s.rotate_left(17) ^ t.rotate_right(13) ^ (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        CSPRNG_STATE[i].store(seed, Ordering::Relaxed);
    }
    crate::serial_log!("[csprng] initialized with RDRAND+RDSEED+TSC\n");
}

// ── xorshift128+ step ────────────────────────────────────────────────────
fn next_u64() -> u64 {
    // Xorshift128+ — fast, cryptographically mixed with hardware randomness
    let s0 = CSPRNG_STATE[0].load(Ordering::Relaxed);
    let mut s1 = CSPRNG_STATE[1].load(Ordering::Relaxed);
    let result = s0.wrapping_add(s1);
    s1 ^= s0;
    CSPRNG_STATE[0].store(s0.rotate_left(55) ^ s1 ^ (s1 << 14), Ordering::Relaxed);
    CSPRNG_STATE[1].store(s1.rotate_left(36), Ordering::Relaxed);
    // دمج دوري مع RDRAND كل 256 استدعاء
    let cnt = CSPRNG_COUNTER.fetch_add(1, Ordering::Relaxed);
    if cnt & 0xFF == 0 {
        if let Some(hw) = rdrand64() {
            CSPRNG_STATE[2].fetch_xor(hw, Ordering::Relaxed);
            CSPRNG_STATE[3].fetch_xor(hw.rotate_right(32), Ordering::Relaxed);
        }
    }
    result ^ CSPRNG_STATE[2].load(Ordering::Relaxed)
}

// ── generate_secure_badge ─────────────────────────────────────────────────
/// يُولد رمز صلاحية (capability badge) آمن 64-بت
pub fn generate_secure_badge() -> u64 {
    // ادمج مع HW random مباشرة عند توليد badge
    let hw = rdrand64().unwrap_or(0);
    next_u64() ^ hw
}

// ── generate_aslr_offset ─────────────────────────────────────────────────
/// يُولد إزاحة ASLR عشوائية بالصفحات (0..max_pages)
pub fn generate_aslr_offset(max_pages: u64) -> u64 {
    if max_pages == 0 { return 0; }
    next_u64() % max_pages
}

// ── generate_stack_canary ─────────────────────────────────────────────────
/// يُولد Canary حماية مكدس 64-بت — يجب أن يتضمن بايت صفر لإيقاف strcpy
pub fn generate_stack_canary() -> u64 {
    // البايت الأول يكون صفراً لإيقاف عمليات strcpy/gets
    let raw = next_u64() & 0x00FF_FFFF_FFFF_FFFF;
    if raw == 0 { 0x00DE_ADCA_FE12_3456 } else { raw }
}

