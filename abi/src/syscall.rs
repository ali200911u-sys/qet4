// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! # عقد استدعاءات النظام والواجهة الثنائية للمستخدم (`qet4_abi::syscall`)
//!
//! المصدر الوحيد للحقيقة بين نواة `qet4` وبرامج فضاء المستخدم (مثل نظام «تمرة»).
//! يحتوي هذا الملف على الثوابت الرقمية وبُنى الـ ABI الخالصة فقط — صفر `unsafe`، صفر `asm!`.
//!
//! # اتفاقية الاستدعاء (x86_64 / AArch64 / RISC-V 64 System Call ABI)
//! - `x86_64`: `rax = num`, `rdi = arg1`, `rsi = arg2`, `rdx = arg3`, `r10 = arg4`, `r8 = arg5`, `r9 = arg6`
//!   (`r10` بدل `rcx`، و`rcx`/`r11` تحجزهما تعليمة `syscall`)
//! - `aarch64`: `x8 = num`, `x0..x5 = arg1..arg6`
//! - `riscv64`: `a7 = num`, `a0..a5 = arg1..arg6`

// ═══════════════════════════════════════════════════════════════════════════════
//  أرقام استدعاءات النظام (Syscall Numbers)
// ═══════════════════════════════════════════════════════════════════════════════

pub const SYS_EXIT:                u64 = 0;
pub const SYS_WRITE:               u64 = 1;
pub const SYS_SEND:                u64 = 2;
pub const SYS_RECV:                u64 = 3;
pub const SYS_YIELD:               u64 = 4;
pub const SYS_SPAWN:               u64 = 5;
pub const SYS_GET_SENDER:          u64 = 6;
pub const SYS_GET_FB_INFO:         u64 = 9;
pub const SYS_RECV2:               u64 = 13;
pub const SYS_SIGNAL:              u64 = 14;
pub const SYS_WAIT_SIGNAL:         u64 = 15;
pub const SYS_IRQ_LISTEN:          u64 = 16;
pub const SYS_IRQ_ACK:             u64 = 17;
pub const SYS_PORT_IO:             u64 = 18;
pub const SYS_DEV_MAP:             u64 = 19;
pub const SYS_SHM_CREATE:          u64 = 20;
pub const SYS_SHM_MAP:             u64 = 21;
pub const SYS_SHM_GRANT:           u64 = 22;
pub const SYS_SHM_UNMAP:           u64 = 23;
pub const SYS_SET_PRIORITY:        u64 = 24;
pub const SYS_GET_PRIORITY:        u64 = 25;
pub const SYS_MMAP:                u64 = 26;
pub const SYS_MUNMAP:              u64 = 27;
pub const SYS_DMA_ALLOC:           u64 = 28;
pub const SYS_PORT_CONNECT:        u64 = 29;
pub const SYS_REBOOT:              u64 = 30;
pub const SYS_SHUTDOWN:            u64 = 31;
pub const SYS_WAITPID:             u64 = 32;
pub const SYS_CAP_GRANT:           u64 = 33;
pub const SYS_CAP_REVOKE:          u64 = 34;
pub const SYS_REPLY:               u64 = 35;
pub const SYS_FASTPATH_CALL:       u64 = 36;
pub const SYS_FASTPATH_REPLY_RECV: u64 = 37;
pub const SYS_ASPACE_CREATE:       u64 = 38;
pub const SYS_THREAD_CREATE:       u64 = 39;
pub const SYS_THREAD_START:        u64 = 40;
pub const SYS_UNTYPED_RETYPE:      u64 = 41;
pub const SYS_IRQ_BIND_FAST:       u64 = 42;
pub const SYS_CALL_REPLY:          u64 = 43;
pub const SYS_REPLY_RECV:          u64 = 44;
pub const SYS_SIGRETURN:           u64 = 45;
pub const SYS_GET_SIG_COOKIE:      u64 = 46;
pub const SYS_PAT_INIT:            u64 = 47;
pub const SYS_FUTEX_WAIT:          u64 = 48;
pub const SYS_FUTEX_WAKE:          u64 = 49;
pub const SYS_WAITSET_CREATE:      u64 = 50;
pub const SYS_WAITSET_WAIT:        u64 = 51;
pub const SYS_FAULT_RECV:          u64 = 52;
pub const SYS_PORT_FREEZE:         u64 = 53;
pub const SYS_PORT_MIGRATE:        u64 = 54;
pub const SYS_PORT_UNFREEZE:       u64 = 55;
pub const SYS_PCI_BIND_DQ:         u64 = 56;
pub const SYS_SNAPSHOT_TAKE:       u64 = 57;
pub const SYS_SNAPSHOT_ROLLBACK:   u64 = 58;
pub const SYS_DEVICE_MAP_MMIO:     u64 = 59;
pub const SYS_IRQ_BIND_ENDPOINT:   u64 = 60;
pub const SYS_PCI_CONFIG_READ:     u64 = 61;
pub const SYS_DEVICE_UNMAP_MMIO:   u64 = 62;
pub const SYS_IOPORT_IN8:          u64 = 63;
pub const SYS_IOPORT_OUT8:         u64 = 64;
pub const SYS_LOG_READ:            u64 = 65;
pub const SYS_MEM_QUOTA_GET:       u64 = 66;
pub const SYS_GET_TIME:            u64 = 67;
pub const SYS_SLEEP:               u64 = 68;
pub const SYS_DMA_FREE:            u64 = 69;
pub const SYS_GET_ARGS:            u64 = 70;
pub const SYS_GET_BOOT_INFO:       u64 = 71;
pub const SYS_ASPACE_MAP:          u64 = 72;
pub const SYS_ASPACE_UNMAP:        u64 = 73;
pub const SYS_EXIT_GROUP:          u64 = 74;
pub const SYS_SET_TLS:             u64 = 75;
pub const SYS_GET_TLS:             u64 = 76;
pub const SYS_PCI_ENUM:            u64 = 77;
pub const SYS_MPROTECT:            u64 = 78;
pub const SYS_EP_CREATE:           u64 = 79;
pub const SYS_CAP_MINT:            u64 = 80;
pub const SYS_CAP_CLOSE:           u64 = 81;
pub const SYS_IPC_OP:              u64 = 82;
pub const SYS_WAITSET_CTL:         u64 = 83;
pub const SYS_PCI_CFG_CTRL:        u64 = 84;

/// استدعاءات الاختبار الذاتي للـ ABI فقط (مفعّلة عبر `feature = "abi-selftest"`)
#[cfg(feature = "abi-selftest")]
pub const SYS_FREE_FRAMES:      u64 = 97;
#[cfg(feature = "abi-selftest")]
pub const SYS_ARG_ECHO:         u64 = 98;
#[cfg(feature = "abi-selftest")]
pub const SYS_GET_SWITCH_COUNT: u64 = 99;

// ═══════════════════════════════════════════════════════════════════════════════
//  أعلام حماية الذاكرة الافتراضية (SYS_MMAP / SYS_MPROTECT)
// ═══════════════════════════════════════════════════════════════════════════════

pub const PROT_NONE:  u64 = 0;
pub const PROT_READ:  u64 = 1 << 0;
pub const PROT_WRITE: u64 = 1 << 1;
pub const PROT_EXEC:  u64 = 1 << 2;
/// حجز كسول (Demand Paging): يخصص الـ VMA فوراً ويربط الإطارات عند أول وصول
pub const PROT_LAZY:  u64 = 1 << 5;

// ═══════════════════════════════════════════════════════════════════════════════
//  أنواع وحقوق القدرات (Capability Types & Rights)
// ═══════════════════════════════════════════════════════════════════════════════

pub const CAP_TYPE_SPAWN:        u64 = 0;
pub const CAP_TYPE_IRQ:          u64 = 1;
pub const CAP_TYPE_IO:           u64 = 2;
pub const CAP_TYPE_SHM:          u64 = 3;
pub const CAP_TYPE_ENDPOINT:     u64 = 4;
pub const CAP_TYPE_DEVICE_MAP:   u64 = 5;
pub const CAP_TYPE_UNTYPED:      u64 = 6;
pub const CAP_TYPE_ENDPOINT_OBJ: u64 = 7;

pub const CAP_READ:  u8 = 1 << 0;
pub const CAP_WRITE: u8 = 1 << 1;
pub const CAP_GRANT: u8 = 1 << 2;
pub const CAP_RW:    u8 = CAP_READ | CAP_WRITE;
pub const CAP_ALL:   u8 = CAP_READ | CAP_WRITE | CAP_GRANT;

// ═══════════════════════════════════════════════════════════════════════════════
//  ثوابت أرشيف Q4RD (Qet4 InitRD)
// ═══════════════════════════════════════════════════════════════════════════════

pub const Q4RD_MAGIC:       [u8; 4] = *b"Q4RD";
pub const Q4RD_VERSION:     u32 = 1;
pub const Q4RD_HEADER_SIZE: usize = 16;
pub const Q4RD_ENTRY_SIZE:  usize = 40;
pub const Q4RD_MAX_ENTRIES: usize = 64;

// ═══════════════════════════════════════════════════════════════════════════════
//  بنية معلومات الـ Framebuffer المُعادة من SYS_GET_FB_INFO
// ═══════════════════════════════════════════════════════════════════════════════

/// معلومات الـ Framebuffer المُعادة من النواة عبر `SYS_GET_FB_INFO` (24 بايت)
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FbInfo {
    pub width:   u32,
    pub height:  u32,
    pub pitch:   u32,
    /// مدمج: `bytes_pp | (r_pos << 8) | (g_pos << 16) | (b_pos << 24)`
    pub fmt:     u32,
    pub phys_lo: u32,
    pub phys_hi: u32,
}

impl FbInfo {
    pub const fn zeroed() -> Self {
        Self {
            width: 0,
            height: 0,
            pitch: 0,
            fmt: 0,
            phys_lo: 0,
            phys_hi: 0,
        }
    }

    #[inline]
    pub const fn bytes_pp(&self) -> u8 {
        (self.fmt & 0xFF) as u8
    }

    #[inline]
    pub const fn r_pos(&self) -> u8 {
        ((self.fmt >> 8) & 0xFF) as u8
    }

    #[inline]
    pub const fn g_pos(&self) -> u8 {
        ((self.fmt >> 16) & 0xFF) as u8
    }

    #[inline]
    pub const fn b_pos(&self) -> u8 {
        ((self.fmt >> 24) & 0xFF) as u8
    }

    #[inline]
    pub const fn r_byte(&self) -> usize {
        (self.r_pos() / 8) as usize
    }

    #[inline]
    pub const fn g_byte(&self) -> usize {
        (self.g_pos() / 8) as usize
    }

    #[inline]
    pub const fn b_byte(&self) -> usize {
        (self.b_pos() / 8) as usize
    }

    #[inline]
    pub const fn phys_addr(&self) -> u64 {
        (self.phys_lo as u64) | ((self.phys_hi as u64) << 32)
    }

    #[inline]
    pub const fn total_bytes(&self) -> usize {
        self.pitch as usize * self.height as usize
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
//  تمرير المعطيات والبيئة ومعلومات الإقلاع لفضاء المستخدم
// ═══════════════════════════════════════════════════════════════════════════════

pub const MAX_SPAWN_ARGS_BYTES: usize = 4096;
pub const USER_BOOT_MAGIC:      u64 = 0x544F_4F42_3454_4551; // "QET4BOOT"
pub const USER_BOOT_CMDLINE_MAX: usize = 256;

/// وسائط إطلاق عملية عبر `SYS_SPAWN(elf_ptr, elf_len, args_ptr, port_out_ptr)` (32 بايت)
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpawnArgs {
    pub argv_ptr: u64,
    pub argv_len: u64,
    pub envp_ptr: u64,
    pub envp_len: u64,
}

impl SpawnArgs {
    pub const fn empty() -> Self {
        Self { argv_ptr: 0, argv_len: 0, envp_ptr: 0, envp_len: 0 }
    }
}

/// رأس بافر `SYS_GET_ARGS(out_ptr, out_cap)`: يتلوه مباشرة `argv` ثم `envp` مفصولين بـ `\0`
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpawnArgsHeader {
    pub argv_len: u32,
    pub envp_len: u32,
}

/// معلومات الإقلاع الآمنة المُعادة من `SYS_GET_BOOT_INFO` (344 بايت)
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserBootInfo {
    pub magic:            u64,
    pub abi_version:      u32,
    pub cpu_count:        u32,
    pub total_ram_bytes:  u64,
    pub usable_ram_bytes: u64,
    pub timer_freq_hz:    u64,
    pub boot_time_ns:     u64,
    pub initrd_base:      u64,
    pub initrd_size:      u64,
    pub dtb_phys:         u64,
    pub rsdp_phys:        u64,
    pub cmdline_len:      u32,
    pub fb_present:       u32,
    pub cmdline:          [u8; USER_BOOT_CMDLINE_MAX],
}

impl UserBootInfo {
    pub const fn zeroed() -> Self {
        Self {
            magic: 0,
            abi_version: 0,
            cpu_count: 0,
            total_ram_bytes: 0,
            usable_ram_bytes: 0,
            timer_freq_hz: 0,
            boot_time_ns: 0,
            initrd_base: 0,
            initrd_size: 0,
            dtb_phys: 0,
            rsdp_phys: 0,
            cmdline_len: 0,
            fb_present: 0,
            cmdline: [0u8; USER_BOOT_CMDLINE_MAX],
        }
    }

    pub fn cmdline_bytes(&self) -> &[u8] {
        let len = (self.cmdline_len as usize).min(USER_BOOT_CMDLINE_MAX);
        &self.cmdline[..len]
    }
}

/// مُكرّر صفري التخصيص للسلاسل المفصولة ببايت صفري (`\0`)
pub struct NulStrIter<'a> {
    rest: &'a [u8],
}

impl<'a> NulStrIter<'a> {
    pub const fn new(data: &'a [u8]) -> Self {
        Self { rest: data }
    }
}

impl<'a> Iterator for NulStrIter<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<Self::Item> {
        while let Some(&0) = self.rest.first() {
            self.rest = &self.rest[1..];
        }
        if self.rest.is_empty() {
            return None;
        }
        match self.rest.iter().position(|&b| b == 0) {
            Some(pos) => {
                let item = &self.rest[..pos];
                self.rest = &self.rest[pos + 1..];
                Some(item)
            }
            None => {
                let item = self.rest;
                self.rest = &[];
                Some(item)
            }
        }
    }
}

/// بيانات مورد BAR واحد لجهاز PCI/PCIe مُكتَشف
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct UserPciBarInfo {
    pub base: u64,
    pub size: u64,
    pub is_64bit: u8,
    pub is_io: u8,
    pub _pad: [u8; 6],
}

impl UserPciBarInfo {
    pub const fn zeroed() -> Self {
        Self {
            base: 0,
            size: 0,
            is_64bit: 0,
            is_io: 0,
            _pad: [0; 6],
        }
    }
}

/// بطاقة تعريف جهاز PCI/PCIe لنداء `SYS_PCI_ENUM`
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct UserPciDeviceInfo {
    pub segment: u16,
    pub bus: u8,
    pub device: u8,
    pub func: u8,
    pub class_code: u8,
    pub subclass: u8,
    pub prog_if: u8,
    pub vendor_id: u16,
    pub device_id: u16,
    pub irq_line: u8,
    pub irq_pin: u8,
    pub bar_count: u8,
    pub has_iommu: u8,
    pub bars: [UserPciBarInfo; 6],
}

impl UserPciDeviceInfo {
    pub const fn zeroed() -> Self {
        Self {
            segment: 0,
            bus: 0,
            device: 0,
            func: 0,
            class_code: 0,
            subclass: 0,
            prog_if: 0,
            vendor_id: 0,
            device_id: 0,
            irq_line: 0,
            irq_pin: 0,
            bar_count: 0,
            has_iommu: 0,
            bars: [UserPciBarInfo::zeroed(); 6],
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
//  عقد الـ IPC القائم على الكائنات وتمرير القدرات (SYS_IPC_OP = 82)
// ═══════════════════════════════════════════════════════════════════════════════

pub const IPC_OP_SEND:       u64 = 0;
pub const IPC_OP_RECV:       u64 = 1;
pub const IPC_OP_CALL:       u64 = 2;
pub const IPC_OP_REPLY:      u64 = 3;
pub const IPC_OP_REPLY_RECV: u64 = 4;

pub const MAX_IPC_DATA_BYTES: usize = 4096;
pub const MAX_IPC_CAPS:       usize = 4;

/// واصف رسالة IPC مع تمرير قدرات (`SYS_IPC_OP`) — `80` بايت
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserIpcMsg {
    pub data_ptr:    u64,
    pub data_len:    u32,
    pub data_cap:    u32,
    pub caps:        [u64; MAX_IPC_CAPS],
    pub cap_count:   u8,
    pub _pad0:       [u8; 7],
    pub badge:       u64,
    pub sender_pid:  u64,
    pub reply_token: u64,
}

impl UserIpcMsg {
    pub const fn zeroed() -> Self {
        Self {
            data_ptr: 0,
            data_len: 0,
            data_cap: 0,
            caps: [u64::MAX; MAX_IPC_CAPS],
            cap_count: 0,
            _pad0: [0; 7],
            badge: 0,
            sender_pid: 0,
            reply_token: 0,
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
//  تعدّد الأحداث والمراقبة غير المتزامنة (SYS_WAITSET_CTL / SYS_WAITSET_WAIT)
// ═══════════════════════════════════════════════════════════════════════════════

pub const WAITSET_CTL_ADD: u64 = 1;
pub const WAITSET_CTL_DEL: u64 = 2;

pub const WAIT_KIND_ENDPOINT: u64 = 1;
pub const WAIT_KIND_IRQ:      u64 = 2;
pub const WAIT_KIND_PROCESS:  u64 = 3;
pub const WAIT_KIND_SIGNAL:   u64 = 4;

pub const EVT_READABLE:    u32 = 1 << 0;
pub const EVT_PEER_CLOSED: u32 = 1 << 1;
pub const EVT_IRQ:         u32 = 1 << 2;
pub const EVT_PROC_EXIT:   u32 = 1 << 3;
pub const EVT_SIGNAL:      u32 = 1 << 4;

/// حدث واحد مُعاد من `SYS_WAITSET_WAIT` (`24` بايت)
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserWaitEvent {
    pub key:    u64,
    pub events: u32,
    pub kind:   u32,
    pub data:   u64,
}

impl UserWaitEvent {
    pub const fn zeroed() -> Self {
        Self { key: 0, events: 0, kind: 0, data: 0 }
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
//  تحكم عتاد PCI/MSI للمشغّلات (SYS_PCI_CFG_CTRL = 84)
// ═══════════════════════════════════════════════════════════════════════════════

pub const PCI_CTRL_ENABLE_BUS_MASTER: u64 = 1;
pub const PCI_CTRL_ALLOC_MSI:         u64 = 2;
pub const PCI_CTRL_DISABLE_INTX:      u64 = 3;

const _: () = {
    assert!(core::mem::size_of::<FbInfo>() == 24, "FbInfo ABI size must stay 24 bytes");
    assert!(core::mem::size_of::<SpawnArgs>() == 32, "SpawnArgs ABI size must stay 32 bytes");
    assert!(core::mem::size_of::<SpawnArgsHeader>() == 8, "SpawnArgsHeader ABI size must stay 8 bytes");
    assert!(core::mem::size_of::<UserBootInfo>() == 344, "UserBootInfo ABI size must stay 344 bytes");
    assert!(core::mem::size_of::<UserPciBarInfo>() == 24, "UserPciBarInfo ABI size must stay 24 bytes");
    assert!(core::mem::size_of::<UserPciDeviceInfo>() == 160, "UserPciDeviceInfo ABI size must stay 160 bytes");
    assert!(core::mem::size_of::<UserIpcMsg>() == 80, "UserIpcMsg ABI size must stay 80 bytes");
    assert!(core::mem::size_of::<UserWaitEvent>() == 24, "UserWaitEvent ABI size must stay 24 bytes");
};
