// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// abi/src/lib.rs
//
// qet4_abi — عقد الواجهة الثنائية الموحدة (ABI)
// ================================================
// المصدر الوحيد للحقيقة لتراكيب الإقلاع وعقد استدعاءات النظام.
// يُستخدم من البوتلودر والنواة وفضاء المستخدم على حدٍّ سواء.

#![no_std]

pub mod boot;
pub mod errno;
pub mod layout;
pub mod syscall;

#[cfg(test)]
mod tests {
    use super::{errno, layout::*, syscall::*};

    #[test]
    fn test_fb_info_layout_and_helpers() {
        assert_eq!(core::mem::size_of::<FbInfo>(), 24);
        let fb = FbInfo {
            width: 1280,
            height: 800,
            pitch: 5120,
            fmt: 4 | (16 << 8) | (8 << 16) | (0 << 24),
            phys_lo: 0x1234_5678,
            phys_hi: 0x0000_0001,
        };
        assert_eq!(fb.bytes_pp(), 4);
        assert_eq!(fb.r_pos(), 16);
        assert_eq!(fb.g_pos(), 8);
        assert_eq!(fb.b_pos(), 0);
        assert_eq!(fb.r_byte(), 2);
        assert_eq!(fb.g_byte(), 1);
        assert_eq!(fb.b_byte(), 0);
        assert_eq!(fb.phys_addr(), 0x0000_0001_1234_5678);
        assert_eq!(fb.total_bytes(), 5120 * 800);
    }

    #[test]
    fn test_syscall_numbers_unique() {
        let nums = [
            SYS_EXIT, SYS_WRITE, SYS_SEND, SYS_RECV, SYS_YIELD, SYS_SPAWN, SYS_GET_SENDER,
            SYS_GET_FB_INFO, SYS_RECV2, SYS_SIGNAL, SYS_WAIT_SIGNAL, SYS_IRQ_LISTEN, SYS_IRQ_ACK,
            SYS_PORT_IO, SYS_DEV_MAP, SYS_SHM_CREATE, SYS_SHM_MAP, SYS_SHM_GRANT, SYS_SHM_UNMAP,
            SYS_SET_PRIORITY, SYS_GET_PRIORITY, SYS_MMAP, SYS_MUNMAP, SYS_DMA_ALLOC,
            SYS_PORT_CONNECT, SYS_REBOOT, SYS_SHUTDOWN, SYS_WAITPID, SYS_CAP_GRANT,
            SYS_CAP_REVOKE, SYS_REPLY, SYS_FASTPATH_CALL, SYS_FASTPATH_REPLY_RECV,
            SYS_ASPACE_CREATE, SYS_THREAD_CREATE, SYS_THREAD_START, SYS_UNTYPED_RETYPE,
            SYS_IRQ_BIND_FAST, SYS_CALL_REPLY, SYS_REPLY_RECV, SYS_SIGRETURN, SYS_GET_SIG_COOKIE,
            SYS_PAT_INIT, SYS_FUTEX_WAIT, SYS_FUTEX_WAKE, SYS_WAITSET_CREATE, SYS_WAITSET_WAIT,
            SYS_FAULT_RECV, SYS_PORT_FREEZE, SYS_PORT_MIGRATE, SYS_PORT_UNFREEZE,
            SYS_PCI_BIND_DQ, SYS_SNAPSHOT_TAKE, SYS_SNAPSHOT_ROLLBACK, SYS_DEVICE_MAP_MMIO,
            SYS_IRQ_BIND_ENDPOINT, SYS_PCI_CONFIG_READ, SYS_DEVICE_UNMAP_MMIO,
            SYS_IOPORT_IN8, SYS_IOPORT_OUT8, SYS_LOG_READ, SYS_MEM_QUOTA_GET,
            SYS_GET_TIME, SYS_SLEEP, SYS_DMA_FREE, SYS_GET_ARGS, SYS_GET_BOOT_INFO,
            SYS_ASPACE_MAP, SYS_ASPACE_UNMAP, SYS_EXIT_GROUP, SYS_SET_TLS, SYS_GET_TLS,
            SYS_PCI_ENUM, SYS_MPROTECT, SYS_EP_CREATE, SYS_CAP_MINT, SYS_CAP_CLOSE,
            SYS_IPC_OP, SYS_WAITSET_CTL, SYS_PCI_CFG_CTRL,
        ];
        for i in 0..nums.len() {
            for j in (i + 1)..nums.len() {
                assert_ne!(nums[i], nums[j], "duplicate syscall number {}", nums[i]);
            }
        }
    }

    #[test]
    fn test_cap_and_q4rd_constants() {
        assert_eq!(CAP_READ | CAP_WRITE, CAP_RW);
        assert_eq!(CAP_READ | CAP_WRITE | CAP_GRANT, CAP_ALL);
        assert_eq!(Q4RD_MAGIC, *b"Q4RD");
        assert_eq!(Q4RD_HEADER_SIZE, 16);
        assert_eq!(Q4RD_ENTRY_SIZE, 40);
        assert_eq!(USER_INITRD_BASE, 0x8800_0000);
        assert_eq!(USER_SPACE_END, 0x0000_0020_0000_0000);
        assert_eq!(errno::err(errno::EPERM), u64::MAX);
        assert!(errno::is_err(errno::err(errno::ETIMEDOUT)));
        assert_eq!(errno::decode(errno::err(errno::ETIMEDOUT)), Some(errno::ETIMEDOUT));
        assert!(!errno::is_err(4096));
    }

    #[test]
    fn test_spawn_args_boot_info_and_nul_iter() {
        assert_eq!(core::mem::size_of::<SpawnArgs>(), 32);
        assert_eq!(core::mem::size_of::<SpawnArgsHeader>(), 8);
        assert_eq!(core::mem::size_of::<UserBootInfo>(), 344);
        assert_eq!(core::mem::size_of::<UserPciBarInfo>(), 24);
        assert_eq!(core::mem::size_of::<UserPciDeviceInfo>(), 160);
        assert_eq!(core::mem::size_of::<UserIpcMsg>(), 80);
        assert_eq!(core::mem::size_of::<UserWaitEvent>(), 24);
        assert_eq!(PROT_NONE, 0);
        assert_eq!(PROT_READ | PROT_WRITE, 3);
        assert_ne!(PROT_LAZY & (PROT_READ | PROT_WRITE | PROT_EXEC), PROT_LAZY);

        let mut iter = NulStrIter::new(b"init\0--verbose\0\0HOME=/\0");
        assert_eq!(iter.next(), Some(&b"init"[..]));
        assert_eq!(iter.next(), Some(&b"--verbose"[..]));
        assert_eq!(iter.next(), Some(&b"HOME=/"[..]));
        assert_eq!(iter.next(), None);

        let mut bi = UserBootInfo::zeroed();
        bi.cmdline[..9].copy_from_slice(b"quiet=1\0\0");
        bi.cmdline_len = 7;
        assert_eq!(bi.cmdline_bytes(), b"quiet=1");
    }
}
