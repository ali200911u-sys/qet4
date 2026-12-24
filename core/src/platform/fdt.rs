// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! Pure #![no_std] Flattened Device Tree (FDT / DTB) Discovery Engine.
//!
//! يقرأ شجرة العتاد المعيارية في ARM64 / RISC-V / Embedded لاكتشاف:
//!   - إجمالي الذاكرة (`memory`)
//!   - منفذ Serial المبكر (`arm,pl011` أو `ns16550a`)
//!   - متحكم المقاطعات (`arm,gic-v3` / `arm,cortex-a15-gic` / `riscv,plic0` / `sifive,plic-1.0.0`)
//!   - ناقل PCIe ECAM (`pci-host-ecam-generic`)


const FDT_MAGIC: u32 = 0xD00D_FEED;
const MAX_DTB_SIZE: usize = 2 * 1024 * 1024;

const FDT_BEGIN_NODE: u32 = 1;
const FDT_END_NODE:   u32 = 2;
const FDT_PROP:       u32 = 3;
const FDT_NOP:        u32 = 4;
const FDT_END:        u32 = 9;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UartKind {
    Unknown,
    Pl011,
    Ns16550Mmio,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IntcKind {
    Unknown,
    GicV2,
    GicV3,
    Plic,
}

pub const MAX_FDT_CPUS: usize = 8;

#[derive(Clone, Copy, Debug)]
pub struct FdtDiscovery {
    pub valid:        bool,
    pub total_ram:    u64,
    pub uart_kind:    UartKind,
    pub uart_base:    u64,
    pub intc_kind:    IntcKind,
    pub intc_base:    u64,
    pub intc_base2:   u64,
    pub timebase_hz:  u32,
    pub pci_ecam:     u64,
    pub pci_ecam_sz:  u64,
    pub cpu_ids:      [u64; MAX_FDT_CPUS],
    pub cpu_count:    usize,
    pub psci_use_smc: bool,
}

impl FdtDiscovery {
    pub const fn empty() -> Self {
        Self {
            valid:        false,
            total_ram:    0,
            uart_kind:    UartKind::Unknown,
            uart_base:    0,
            intc_kind:    IntcKind::Unknown,
            intc_base:    0,
            intc_base2:   0,
            timebase_hz:  0,
            pci_ecam:     0,
            pci_ecam_sz:  0,
            cpu_ids:      [0; MAX_FDT_CPUS],
            cpu_count:    0,
            psci_use_smc: false,
        }
    }
}

#[inline]
unsafe fn read_be32(base: *const u8, off: usize) -> u32 {
    let p = base.add(off);
    u32::from_be_bytes([*p, *p.add(1), *p.add(2), *p.add(3)])
}

#[inline]
unsafe fn cstr_slice<'a>(base: *const u8, off: usize, limit: usize) -> &'a [u8] {
    if off >= limit { return &[]; }
    let mut len = 0usize;
    while off + len < limit && *base.add(off + len) != 0 {
        len += 1;
    }
    core::slice::from_raw_parts(base.add(off), len)
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

unsafe fn read_cells(data: &[u8], offset: usize, cells: usize) -> Option<u64> {
    if cells == 0 || cells > 2 || offset + cells * 4 > data.len() {
        return None;
    }
    if cells == 1 {
        let p = data.as_ptr().add(offset);
        Some(u32::from_be_bytes([*p, *p.add(1), *p.add(2), *p.add(3)]) as u64)
    } else {
        let p = data.as_ptr().add(offset);
        let hi = u32::from_be_bytes([*p, *p.add(1), *p.add(2), *p.add(3)]) as u64;
        let lo = u32::from_be_bytes([*p.add(4), *p.add(5), *p.add(6), *p.add(7)]) as u64;
        Some((hi << 32) | lo)
    }
}

/// تحليل Flattened Device Tree (FDT) من عنوانها الفيزيائي/الافتراضي
///
/// # Safety
/// يجب أن يشير `dtb_ptr` إلى منطقة مقروءة تبدأ برأس FDT صالح.
pub unsafe fn parse_fdt(dtb_ptr: *const u8) -> FdtDiscovery {
    let mut out = FdtDiscovery::empty();
    if dtb_ptr.is_null() { return out; }

    if read_be32(dtb_ptr, 0) != FDT_MAGIC {
        return out;
    }
    let totalsize     = read_be32(dtb_ptr, 4) as usize;
    let off_struct    = read_be32(dtb_ptr, 8) as usize;
    let off_strings   = read_be32(dtb_ptr, 12) as usize;
    let size_strings  = read_be32(dtb_ptr, 32) as usize;
    let size_struct   = read_be32(dtb_ptr, 36) as usize;

    if totalsize < 40 || totalsize > MAX_DTB_SIZE { return out; }
    if off_struct >= totalsize || off_strings >= totalsize { return out; }
    let struct_end = off_struct.saturating_add(size_struct).min(totalsize);
    let strings_end = off_strings.saturating_add(size_strings).min(totalsize);

    out.valid = true;

    let mut addr_cells = 2usize;
    let mut size_cells = 2usize;
    let mut cpus_addr_cells = 1usize;
    let mut in_cpus = false;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum NodeKind { Other, Root, Memory, UartPl011, Uart16550, GicV2, GicV3, Plic, PciEcam, Cpu, Psci }

    let mut cur_kind = NodeKind::Other;
    let mut cur_reg: (u64, u64) = (0, 0);
    let mut cur_reg2: u64 = 0;
    let mut has_reg = false;
    let mut cur_cpu_id: u64 = 0;
    let mut has_cpu_reg = false;
    let mut depth: usize = 0;
    let mut pos = off_struct;

    while pos + 4 <= struct_end {
        let token = read_be32(dtb_ptr, pos);
        pos += 4;
        match token {
            FDT_BEGIN_NODE => {
                let name = cstr_slice(dtb_ptr, pos, struct_end);
                let step = (name.len() + 1 + 3) & !3;
                pos = pos.saturating_add(step);
                depth += 1;
                if depth == 2 && name == b"cpus" {
                    in_cpus = true;
                }
                cur_kind = if depth == 1 && name.is_empty() {
                    NodeKind::Root
                } else if name.starts_with(b"memory") {
                    NodeKind::Memory
                } else if in_cpus && depth == 3 && (name.starts_with(b"cpu@") || name == b"cpu") {
                    NodeKind::Cpu
                } else if depth == 2 && name.starts_with(b"psci") {
                    NodeKind::Psci
                } else {
                    NodeKind::Other
                };
                cur_reg = (0, 0);
                cur_reg2 = 0;
                has_reg = false;
                cur_cpu_id = 0;
                has_cpu_reg = false;
            }
            FDT_END_NODE => {
                if cur_kind == NodeKind::Cpu && has_cpu_reg && out.cpu_count < MAX_FDT_CPUS {
                    let dup = out.cpu_ids[..out.cpu_count].iter().any(|&id| id == cur_cpu_id);
                    if !dup {
                        out.cpu_ids[out.cpu_count] = cur_cpu_id;
                        out.cpu_count += 1;
                    }
                } else if has_reg {
                    match cur_kind {
                        NodeKind::Memory => out.total_ram = out.total_ram.saturating_add(cur_reg.1),
                        NodeKind::UartPl011 if out.uart_base == 0 => {
                            out.uart_kind = UartKind::Pl011;
                            out.uart_base = cur_reg.0;
                        }
                        NodeKind::Uart16550 if out.uart_base == 0 => {
                            out.uart_kind = UartKind::Ns16550Mmio;
                            out.uart_base = cur_reg.0;
                        }
                        NodeKind::GicV3 if out.intc_base == 0 => {
                            out.intc_kind = IntcKind::GicV3;
                            out.intc_base = cur_reg.0;
                            out.intc_base2 = cur_reg2;
                        }
                        NodeKind::GicV2 if out.intc_base == 0 => {
                            out.intc_kind = IntcKind::GicV2;
                            out.intc_base = cur_reg.0;
                            out.intc_base2 = cur_reg2;
                        }
                        NodeKind::Plic if out.intc_base == 0 => {
                            out.intc_kind = IntcKind::Plic;
                            out.intc_base = cur_reg.0;
                        }
                        NodeKind::PciEcam if out.pci_ecam == 0 => {
                            out.pci_ecam = cur_reg.0;
                            out.pci_ecam_sz = cur_reg.1;
                        }
                        _ => {}
                    }
                }
                if depth == 2 && in_cpus {
                    in_cpus = false;
                }
                depth = depth.saturating_sub(1);
                cur_kind = NodeKind::Other;
                has_reg = false;
                has_cpu_reg = false;
            }
            FDT_PROP => {
                if pos + 8 > struct_end { break; }
                let plen = read_be32(dtb_ptr, pos) as usize;
                let nameoff = read_be32(dtb_ptr, pos + 4) as usize;
                pos += 8;
                if pos + plen > struct_end { break; }

                let pname = cstr_slice(dtb_ptr, off_strings + nameoff, strings_end);
                let pdata = core::slice::from_raw_parts(dtb_ptr.add(pos), plen);

                if depth == 1 {
                    if pname == b"#address-cells" && plen == 4 {
                        if let Some(v) = read_cells(pdata, 0, 1) {
                            addr_cells = (v as usize).clamp(1, 2);
                        }
                    } else if pname == b"#size-cells" && plen == 4 {
                        if let Some(v) = read_cells(pdata, 0, 1) {
                            size_cells = (v as usize).clamp(1, 2);
                        }
                    }
                } else if in_cpus && depth == 2 && pname == b"#address-cells" && plen == 4 {
                    if let Some(v) = read_cells(pdata, 0, 1) {
                        cpus_addr_cells = (v as usize).clamp(1, 2);
                    }
                }

                if pname == b"timebase-frequency" && plen == 4 && out.timebase_hz == 0 {
                    if let Some(hz) = read_cells(pdata, 0, 1) {
                        out.timebase_hz = hz as u32;
                    }
                } else if pname == b"device_type" && contains_subslice(pdata, b"memory") {
                    cur_kind = NodeKind::Memory;
                } else if pname == b"device_type" && contains_subslice(pdata, b"cpu") {
                    cur_kind = NodeKind::Cpu;
                } else if cur_kind == NodeKind::Psci && pname == b"method" && contains_subslice(pdata, b"smc") {
                    out.psci_use_smc = true;
                } else if pname == b"compatible" {
                    if contains_subslice(pdata, b"arm,pl011") {
                        cur_kind = NodeKind::UartPl011;
                    } else if contains_subslice(pdata, b"ns16550a") || contains_subslice(pdata, b"ns16550") {
                        cur_kind = NodeKind::Uart16550;
                    } else if contains_subslice(pdata, b"arm,gic-v3") {
                        cur_kind = NodeKind::GicV3;
                    } else if contains_subslice(pdata, b"arm,cortex-a15-gic") || contains_subslice(pdata, b"arm,gic-400") {
                        cur_kind = NodeKind::GicV2;
                    } else if contains_subslice(pdata, b"riscv,plic0") || contains_subslice(pdata, b"sifive,plic-1.0.0") {
                        cur_kind = NodeKind::Plic;
                    } else if contains_subslice(pdata, b"pci-host-ecam-generic") {
                        cur_kind = NodeKind::PciEcam;
                    } else if contains_subslice(pdata, b"arm,psci") {
                        cur_kind = NodeKind::Psci;
                    }
                } else if pname == b"reg" {
                    if cur_kind == NodeKind::Cpu {
                        if let Some(id) = read_cells(pdata, 0, cpus_addr_cells) {
                            cur_cpu_id = id;
                            has_cpu_reg = true;
                        }
                    } else {
                        let tuple_bytes = (addr_cells + size_cells) * 4;
                        if let (Some(addr), Some(sz)) = (
                            read_cells(pdata, 0, addr_cells),
                            read_cells(pdata, addr_cells * 4, size_cells),
                        ) {
                            cur_reg = (addr, sz);
                            cur_reg2 = if pdata.len() >= tuple_bytes + addr_cells * 4 {
                                read_cells(pdata, tuple_bytes, addr_cells).unwrap_or(0)
                            } else {
                                0
                            };
                            has_reg = true;
                        }
                    }
                }

                pos = pos.saturating_add((plen + 3) & !3);
            }
            FDT_NOP => {}
            FDT_END | _ => break,
        }
    }

    out
}
