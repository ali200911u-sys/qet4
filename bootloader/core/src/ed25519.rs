// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! Pure `no_std`, zero-allocation RFC 6234 SHA-512 + RFC 8032 Ed25519 signature verifier.
//! Designed for UEFI bootloaders across x86_64, AArch64, and RISC-V.

// ── Streaming SHA-512 (RFC 6234) ────────────────────────────────────────────

const SHA512_K: [u64; 80] = [
    0x428a2f98d728ae22, 0x7137449123ef65cd, 0xb5c0fbcfec4d3b2f, 0xe9b5dba58189dbbc,
    0x3956c25bf348b538, 0x59f111f1b605d019, 0x923f82a4af194f9b, 0xab1c5ed5da6d8118,
    0xd807aa98a3030242, 0x12835b0145706fbe, 0x243185be4ee4b28c, 0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f, 0x80deb1fe3b1696b1, 0x9bdc06a725c71235, 0xc19bf174cf692694,
    0xe49b69c19ef14ad2, 0xefbe4786384f25e3, 0x0fc19dc68b8cd5b5, 0x240ca1cc77ac9c65,
    0x2de92c6f592b0275, 0x4a7484aa6ea6e483, 0x5cb0a9dcbd41fbd4, 0x76f988da831153b5,
    0x983e5152ee66dfab, 0xa831c66d2db43210, 0xb00327c898fb213f, 0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2, 0xd5a79147930aa725, 0x06ca6351e003826f, 0x142929670a0e6e70,
    0x27b70a8546d22ffc, 0x2e1b21385c26c926, 0x4d2c6dfc5ac42aed, 0x53380d139d95b3df,
    0x650a73548baf63de, 0x766a0abb3c77b2a8, 0x81c2c92e47edaee6, 0x92722c851482353b,
    0xa2bfe8a14cf10364, 0xa81a664bbc423001, 0xc24b8b70d0f89791, 0xc76c51a30654be30,
    0xd192e819d6ef5218, 0xd69906245565a910, 0xf40e35855771202a, 0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8, 0x1e376c085141ab53, 0x2748774cdf8eeb99, 0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63, 0x4ed8aa4ae3418acb, 0x5b9cca4f7763e373, 0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc, 0x78a5636f43172f60, 0x84c87814a1f0ab72, 0x8cc702081a6439ec,
    0x90befffa23631e28, 0xa4506cebde82bde9, 0xbef9a3f7b2c67915, 0xc67178f2e372532b,
    0xca273eceea26619c, 0xd186b8c721c0c207, 0xeada7dd6cde0eb1e, 0xf57d4f7fee6ed178,
    0x06f067aa72176fba, 0x0a637dc5a2c898a6, 0x113f9804bef90dae, 0x1b710b35131c471b,
    0x28db77f523047d84, 0x32caab7b40c72493, 0x3c9ebe0a15c9bebc, 0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6, 0x597f299cfc657e2a, 0x5fcb6fab3ad6faec, 0x6c44198c4a475817,
];

#[derive(Clone)]
pub struct Sha512 {
    state: [u64; 8],
    buf:   [u8; 128],
    buflen: usize,
    total_bits: u128,
}

impl Sha512 {
    pub const fn new() -> Self {
        Self {
            state: [
                0x6a09e667f3bcc908, 0xbb67ae8584caa73b, 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1,
                0x510e527fade682d1, 0x9b05688c2b3e6c1f, 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179,
            ],
            buf: [0u8; 128],
            buflen: 0,
            total_bits: 0,
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        self.total_bits = self.total_bits.wrapping_add((data.len() as u128) * 8);
        let mut i = 0;
        if self.buflen > 0 {
            let need = 128 - self.buflen;
            let take = need.min(data.len());
            self.buf[self.buflen..self.buflen + take].copy_from_slice(&data[..take]);
            self.buflen += take;
            i += take;
            if self.buflen == 128 {
                let block = self.buf;
                compress(&mut self.state, &block);
                self.buflen = 0;
            }
        }
        while i + 128 <= data.len() {
            compress(&mut self.state, &data[i..i + 128]);
            i += 128;
        }
        if i < data.len() {
            let rem = data.len() - i;
            self.buf[..rem].copy_from_slice(&data[i..]);
            self.buflen = rem;
        }
    }

    pub fn finalize(mut self) -> [u8; 64] {
        self.buf[self.buflen] = 0x80;
        self.buflen += 1;
        if self.buflen > 112 {
            for b in &mut self.buf[self.buflen..128] { *b = 0; }
            let block = self.buf;
            compress(&mut self.state, &block);
            self.buflen = 0;
        }
        for b in &mut self.buf[self.buflen..112] { *b = 0; }
        self.buf[112..128].copy_from_slice(&self.total_bits.to_be_bytes());
        let block = self.buf;
        compress(&mut self.state, &block);

        let mut out = [0u8; 64];
        for (idx, word) in self.state.iter().enumerate() {
            out[idx * 8..(idx + 1) * 8].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

fn compress(state: &mut [u64; 8], block: &[u8]) {
    let mut w = [0u64; 80];
    for t in 0..16 {
        let off = t * 8;
        w[t] = u64::from_be_bytes([
            block[off], block[off + 1], block[off + 2], block[off + 3],
            block[off + 4], block[off + 5], block[off + 6], block[off + 7],
        ]);
    }
    for t in 16..80 {
        let s0 = w[t - 15].rotate_right(1) ^ w[t - 15].rotate_right(8) ^ (w[t - 15] >> 7);
        let s1 = w[t - 2].rotate_right(19) ^ w[t - 2].rotate_right(61) ^ (w[t - 2] >> 6);
        w[t] = w[t - 16].wrapping_add(s0).wrapping_add(w[t - 7]).wrapping_add(s1);
    }

    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for t in 0..80 {
        let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
        let ch = (e & f) ^ ((!e) & g);
        let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(SHA512_K[t]).wrapping_add(w[t]);
        let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);

        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }

    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
    state[5] = state[5].wrapping_add(f);
    state[6] = state[6].wrapping_add(g);
    state[7] = state[7].wrapping_add(h);
}

// ── Field Arithmetic modulo p = 2^255 - 19 (5-limb radix 2^51) ───────────────

const LIMB_MASK: u64 = (1u64 << 51) - 1;

#[derive(Clone, Copy, Debug)]
struct Fe([u64; 5]);

impl Fe {
    const ZERO: Fe = Fe([0, 0, 0, 0, 0]);
    const ONE: Fe  = Fe([1, 0, 0, 0, 0]);

    fn from_bytes(b: &[u8; 32]) -> Fe {
        let t0 = u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
        let t1 = u64::from_le_bytes([b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13]]);
        let t2 = u64::from_le_bytes([b[12], b[13], b[14], b[15], b[16], b[17], b[18], b[19]]);
        let t3 = u64::from_le_bytes([b[19], b[20], b[21], b[22], b[23], b[24], b[25], b[26]]);
        let t4 = u64::from_le_bytes([b[24], b[25], b[26], b[27], b[28], b[29], b[30], b[31]]);

        Fe([
            t0 & LIMB_MASK,
            (t1 >> 3) & LIMB_MASK,
            (t2 >> 6) & LIMB_MASK,
            (t3 >> 1) & LIMB_MASK,
            (t4 >> 12) & LIMB_MASK,
        ])
    }

    fn reduce(&self) -> Fe {
        let mut h = self.0;
        let c = h[0] >> 51; h[1] += c; h[0] &= LIMB_MASK;
        let c = h[1] >> 51; h[2] += c; h[1] &= LIMB_MASK;
        let c = h[2] >> 51; h[3] += c; h[2] &= LIMB_MASK;
        let c = h[3] >> 51; h[4] += c; h[3] &= LIMB_MASK;
        let c = h[4] >> 51; h[0] += c * 19; h[4] &= LIMB_MASK;
        let c = h[0] >> 51; h[1] += c; h[0] &= LIMB_MASK;

        let mut q = (h[0] + 19) >> 51;
        q = (h[1] + q) >> 51;
        q = (h[2] + q) >> 51;
        q = (h[3] + q) >> 51;
        q = (h[4] + q) >> 51;

        h[0] += 19 * q;
        let c = h[0] >> 51; h[1] += c; h[0] &= LIMB_MASK;
        let c = h[1] >> 51; h[2] += c; h[1] &= LIMB_MASK;
        let c = h[2] >> 51; h[3] += c; h[2] &= LIMB_MASK;
        let c = h[3] >> 51; h[4] += c; h[3] &= LIMB_MASK;
        h[4] &= LIMB_MASK;
        Fe(h)
    }

    fn to_bytes(&self) -> [u8; 32] {
        let h = self.reduce().0;
        let mut out = [0u8; 32];
        let v0 = h[0] | (h[1] << 51);
        let v1 = (h[1] >> 13) | (h[2] << 38);
        let v2 = (h[2] >> 26) | (h[3] << 25);
        let v3 = (h[3] >> 39) | (h[4] << 12);
        out[0..8].copy_from_slice(&v0.to_le_bytes());
        out[8..16].copy_from_slice(&v1.to_le_bytes());
        out[16..24].copy_from_slice(&v2.to_le_bytes());
        out[24..32].copy_from_slice(&v3.to_le_bytes());
        out
    }

    fn add(&self, rhs: &Fe) -> Fe {
        Fe([
            self.0[0] + rhs.0[0],
            self.0[1] + rhs.0[1],
            self.0[2] + rhs.0[2],
            self.0[3] + rhs.0[3],
            self.0[4] + rhs.0[4],
        ]).reduce()
    }

    fn sub(&self, rhs: &Fe) -> Fe {
        // Add 2*p to keep all limbs non-negative before reducing
        const P0: u64 = 2 * ((1u64 << 51) - 19);
        const P1234: u64 = 2 * ((1u64 << 51) - 1);
        let a = self.reduce().0;
        let b = rhs.reduce().0;
        Fe([
            a[0] + P0 - b[0],
            a[1] + P1234 - b[1],
            a[2] + P1234 - b[2],
            a[3] + P1234 - b[3],
            a[4] + P1234 - b[4],
        ]).reduce()
    }

    fn neg(&self) -> Fe {
        Fe::ZERO.sub(self)
    }

    fn mul(&self, rhs: &Fe) -> Fe {
        let f = self.0;
        let g = rhs.0;
        let f0 = f[0] as u128; let f1 = f[1] as u128; let f2 = f[2] as u128;
        let f3 = f[3] as u128; let f4 = f[4] as u128;
        let g0 = g[0] as u128; let g1 = g[1] as u128; let g2 = g[2] as u128;
        let g3 = g[3] as u128; let g4 = g[4] as u128;

        let g1_19 = g1 * 19; let g2_19 = g2 * 19; let g3_19 = g3 * 19; let g4_19 = g4 * 19;

        let mut h0 = f0 * g0 + f1 * g4_19 + f2 * g3_19 + f3 * g2_19 + f4 * g1_19;
        let mut h1 = f0 * g1 + f1 * g0    + f2 * g4_19 + f3 * g3_19 + f4 * g2_19;
        let mut h2 = f0 * g2 + f1 * g1    + f2 * g0    + f3 * g4_19 + f4 * g3_19;
        let mut h3 = f0 * g3 + f1 * g2    + f2 * g1    + f3 * g0    + f4 * g4_19;
        let mut h4 = f0 * g4 + f1 * g3    + f2 * g2    + f3 * g1    + f4 * g0;

        let c = h0 >> 51; h1 += c; h0 &= LIMB_MASK as u128;
        let c = h1 >> 51; h2 += c; h1 &= LIMB_MASK as u128;
        let c = h2 >> 51; h3 += c; h2 &= LIMB_MASK as u128;
        let c = h3 >> 51; h4 += c; h3 &= LIMB_MASK as u128;
        let c = h4 >> 51; h0 += c * 19; h4 &= LIMB_MASK as u128;
        let c = h0 >> 51; h1 += c; h0 &= LIMB_MASK as u128;

        Fe([h0 as u64, h1 as u64, h2 as u64, h3 as u64, h4 as u64])
    }

    fn sq(&self) -> Fe {
        self.mul(self)
    }

    /// Compute self^((p - 5) / 8) = self^(2^252 - 3)
    fn pow22523(&self) -> Fe {
        let mut t0 = self.sq();
        let mut t1 = t0.sq().sq();
        t1 = self.mul(&t1);
        t0 = t0.mul(&t1);
        t0 = t0.sq();
        t0 = t1.mul(&t0);
        let mut t2 = t0.sq();
        for _ in 1..5 { t2 = t2.sq(); }
        t0 = t2.mul(&t0);
        t2 = t0.sq();
        for _ in 1..10 { t2 = t2.sq(); }
        t1 = t2.mul(&t0);
        let mut t3 = t1.sq();
        for _ in 1..20 { t3 = t3.sq(); }
        t1 = t3.mul(&t1);
        t1 = t1.sq();
        for _ in 1..10 { t1 = t1.sq(); }
        t0 = t1.mul(&t0);
        t2 = t0.sq();
        for _ in 1..50 { t2 = t2.sq(); }
        t1 = t2.mul(&t0);
        t3 = t1.sq();
        for _ in 1..100 { t3 = t3.sq(); }
        t1 = t3.mul(&t1);
        t1 = t1.sq();
        for _ in 1..50 { t1 = t1.sq(); }
        t0 = t1.mul(&t0);
        t0 = t0.sq().sq();
        self.mul(&t0)
    }

    fn is_zero(&self) -> bool {
        self.to_bytes().iter().all(|&b| b == 0)
    }

    fn is_negative(&self) -> bool {
        (self.to_bytes()[0] & 1) != 0
    }
}

// Constants: d = -121665/121666 mod p, sqrt(-1) = 2^((p-1)/4) mod p
const FE_D: Fe = Fe([
    0x0003_4DCA_1359_78A3,
    0x0001_A828_3B15_6EBD,
    0x0005_E7A2_6001_C029,
    0x0007_39C6_63A0_3CBB,
    0x0005_2036_CEE2_B6FF,
]);

const FE_D2: Fe = Fe([
    0x0006_9B94_26B2_F159,
    0x0003_5050_762A_DD7A,
    0x0003_CF44_C003_8052,
    0x0006_738C_C740_7977,
    0x0002_406D_9DC5_6DFF,
]);

const FE_SQRT_M1: Fe = Fe([
    0x0006_1B27_4A0E_A0B0,
    0x0000_D5A5_FC8F_189D,
    0x0007_EF5E_9CBD_0C60,
    0x0007_8595_A680_4C9E,
    0x0002_B832_4804_FC1D,
]);

// Base point B = (Bx, By) in extended homogeneous coordinates
const BASE_X: Fe = Fe([
    0x0006_2D60_8F25_D51A,
    0x0004_12A4_B4F6_592A,
    0x0007_5B71_71A4_B31D,
    0x0001_FF60_5271_18FE,
    0x0002_1693_6D3C_D6E5,
]);

const BASE_Y: Fe = Fe([
    0x0006_6666_6666_6658,
    0x0004_CCCC_CCCC_CCCC,
    0x0001_9999_9999_9999,
    0x0003_3333_3333_3333,
    0x0006_6666_6666_6666,
]);

// ── Extended Twisted Edwards Point Arithmetic (X:Y:Z:T) ──────────────────────

#[derive(Clone, Copy)]
struct Ge {
    x: Fe,
    y: Fe,
    z: Fe,
    t: Fe,
}

impl Ge {
    fn identity() -> Self {
        Self { x: Fe::ZERO, y: Fe::ONE, z: Fe::ONE, t: Fe::ZERO }
    }

    fn base_point() -> Self {
        Self { x: BASE_X, y: BASE_Y, z: Fe::ONE, t: BASE_X.mul(&BASE_Y) }
    }

    /// Check canonical encoding `enc` < p before decompressing RFC 8032 §5.1.3
    fn from_bytes(enc: &[u8; 32]) -> Option<Self> {
        // Canonical y check: p = 2^255 - 19 = [0xED, 0xFF, ..., 0xFF, 0x7F]
        let mut y_bytes = *enc;
        let x_sign = (y_bytes[31] >> 7) & 1;
        y_bytes[31] &= 0x7F;

        let p_bytes: [u8; 32] = [
            0xed, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
            0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
            0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
            0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f,
        ];
        // Reject y >= p
        let mut less = false;
        for idx in (0..32).rev() {
            if y_bytes[idx] < p_bytes[idx] {
                less = true;
                break;
            }
            if y_bytes[idx] > p_bytes[idx] {
                return None;
            }
        }
        if !less {
            return None;
        }

        let y = Fe::from_bytes(&y_bytes);
        let y2 = y.sq();
        let u = y2.sub(&Fe::ONE);
        let v = y2.mul(&FE_D).add(&Fe::ONE);

        // x = u * v^3 * (u * v^7)^((p-5)/8)
        let v3 = v.sq().mul(&v);
        let v7 = v3.sq().mul(&v);
        let uv3 = u.mul(&v3);
        let uv7 = u.mul(&v7);
        let mut x = uv3.mul(&uv7.pow22523());

        // Check v * x^2 == u or v * x^2 == -u
        let vx2 = v.mul(&x.sq());
        let diff_pos = vx2.sub(&u);
        if !diff_pos.is_zero() {
            let diff_neg = vx2.add(&u);
            if !diff_neg.is_zero() {
                return None;
            }
            x = x.mul(&FE_SQRT_M1);
        }

        if x.is_zero() && x_sign == 1 {
            return None;
        }
        if (x.is_negative() as u8) != x_sign {
            x = x.neg();
        }

        Some(Self { x, y, z: Fe::ONE, t: x.mul(&y) })
    }

    fn double(&self) -> Self {
        let a = self.x.sq();
        let b = self.y.sq();
        let c = self.z.sq().add(&self.z.sq());
        let h = a.add(&b);
        let e = h.sub(&self.x.add(&self.y).sq());
        let g = a.sub(&b);
        let f = c.add(&g);
        Self {
            x: e.mul(&f),
            y: g.mul(&h),
            z: f.mul(&g),
            t: e.mul(&h),
        }
    }

    fn add(&self, q: &Self) -> Self {
        let a = self.y.sub(&self.x).mul(&q.y.sub(&q.x));
        let b = self.y.add(&self.x).mul(&q.y.add(&q.x));
        let c = self.t.mul(&FE_D2).mul(&q.t);
        let d = self.z.mul(&q.z);
        let d = d.add(&d);
        let e = b.sub(&a);
        let f = d.sub(&c);
        let g = d.add(&c);
        let h = b.add(&a);
        Self {
            x: e.mul(&f),
            y: g.mul(&h),
            z: f.mul(&g),
            t: e.mul(&h),
        }
    }

    fn neg(&self) -> Self {
        Self { x: self.x.neg(), y: self.y, z: self.z, t: self.t.neg() }
    }

    fn scalar_mul(&self, s: &[u8; 32]) -> Self {
        let mut acc = Self::identity();
        for bit_idx in (0..256).rev() {
            acc = acc.double();
            let byte = s[bit_idx / 8];
            if (byte >> (bit_idx % 8)) & 1 != 0 {
                acc = acc.add(self);
            }
        }
        acc
    }

    fn mul_by_cofactor_8(&self) -> Self {
        self.double().double().double()
    }

    fn is_identity_after_8(&self) -> bool {
        // Point (X:Y:Z) == identity iff X == 0 and Y == Z (modulo p)
        self.x.is_zero() && self.y.sub(&self.z).is_zero()
    }
}

// ── Scalar Reduction modulo L = 2^252 + 27742317777372353535851937790883648493 ──

// L in little-endian u8[32]
const L_BYTES: [u8; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58,
    0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10,
];

/// Canonical check s < L (RFC 8032 §5.1.7)
fn is_canonical_scalar(s: &[u8; 32]) -> bool {
    for i in (0..32).rev() {
        if s[i] < L_BYTES[i] { return true; }
        if s[i] > L_BYTES[i] { return false; }
    }
    false // s == L is non-canonical
}

/// Reduce 64-byte little-endian integer mod L cleanly in base 2^32 limbs
fn sc_reduce(input: &[u8; 64]) -> [u8; 32] {
    // 512-bit integer modulo L = 2^252 + C, where C < 2^125
    // Standard bit-by-bit Barrett/shift-subtract (runs once per signature verify, ~512 cycles)
    let mut rem = [0u64; 9]; // up to 253+ bits in 32-bit limbs
    let mut l_limbs = [0u64; 9];
    for i in 0..8 {
        l_limbs[i] = u32::from_le_bytes([
            L_BYTES[i * 4], L_BYTES[i * 4 + 1], L_BYTES[i * 4 + 2], L_BYTES[i * 4 + 3],
        ]) as u64;
    }

    for bit_idx in (0..512).rev() {
        // rem <<= 1
        let mut carry = ((input[bit_idx / 8] >> (bit_idx % 8)) & 1) as u64;
        for limb in rem.iter_mut() {
            let v = (*limb << 1) | carry;
            *limb = v & 0xFFFF_FFFF;
            carry = v >> 32;
        }
        // if rem >= L { rem -= L }
        let mut ge = true;
        for i in (0..9).rev() {
            if rem[i] > l_limbs[i] { ge = true; break; }
            if rem[i] < l_limbs[i] { ge = false; break; }
        }
        if ge {
            let mut borrow: i64 = 0;
            for i in 0..9 {
                let diff = (rem[i] as i64) - (l_limbs[i] as i64) - borrow;
                if diff < 0 {
                    rem[i] = (diff + (1i64 << 32)) as u64;
                    borrow = 1;
                } else {
                    rem[i] = diff as u64;
                    borrow = 0;
                }
            }
        }
    }

    let mut out = [0u8; 32];
    for i in 0..8 {
        out[i * 4..i * 4 + 4].copy_from_slice(&(rem[i] as u32).to_le_bytes());
    }
    out
}

// ── Streaming Ed25519 Signature Verifier (RFC 8032 §5.1.7) ─────────────────

#[derive(Clone)]
pub struct Ed25519Verifier {
    r_point: Ge,
    a_point: Ge,
    s_bytes: [u8; 32],
    sha512:  Sha512,
    valid_encoding: bool,
}

impl Ed25519Verifier {
    pub fn new(pub_key: &[u8; 32], sig: &[u8; 64]) -> Self {
        let mut r_enc = [0u8; 32];
        let mut s_enc = [0u8; 32];
        r_enc.copy_from_slice(&sig[0..32]);
        s_enc.copy_from_slice(&sig[32..64]);

        let a_opt = Ge::from_bytes(pub_key);
        let r_opt = Ge::from_bytes(&r_enc);
        let s_ok = is_canonical_scalar(&s_enc);

        let mut sha = Sha512::new();
        sha.update(&r_enc);
        sha.update(pub_key);

        match (a_opt, r_opt, s_ok) {
            (Some(a), Some(r), true) => Self {
                r_point: r,
                a_point: a,
                s_bytes: s_enc,
                sha512:  sha,
                valid_encoding: true,
            },
            _ => Self {
                r_point: Ge::identity(),
                a_point: Ge::identity(),
                s_bytes: [0u8; 32],
                sha512:  sha,
                valid_encoding: false,
            },
        }
    }

    pub fn update(&mut self, chunk: &[u8]) {
        if self.valid_encoding {
            self.sha512.update(chunk);
        }
    }

    /// RFC 8032 §5.1.7 cofactored verification: [8][S]B == [8]R + [8][k]A
    pub fn verify(self) -> bool {
        if !self.valid_encoding {
            return false;
        }
        let h_digest = self.sha512.finalize();
        let k = sc_reduce(&h_digest);

        let sb = Ge::base_point().scalar_mul(&self.s_bytes);
        let ka = self.a_point.scalar_mul(&k);
        let rhs = self.r_point.add(&ka);
        let diff = sb.add(&rhs.neg()).mul_by_cofactor_8();
        diff.is_identity_after_8()
    }
}

/// One-shot Ed25519 signature verification helper
pub fn ed25519_verify(pub_key: &[u8; 32], msg: &[u8], sig: &[u8; 64]) -> bool {
    let mut v = Ed25519Verifier::new(pub_key, sig);
    v.update(msg);
    v.verify()
}
