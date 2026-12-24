// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! abi_init — مهمة جذر مستقلة للاختبار الذاتي لعقد النواة (`--abi-test`)
//!
//! تعتمد فقط على `qet4_abi` دون أي اعتماد على فضاء مستخدم خارجي.

#![no_std]
#![no_main]

use qet4_abi::errno::{self, EACCES, EPIPE, ETIMEDOUT};
use qet4_abi::layout::USER_INITRD_BASE;
use qet4_abi::syscall::{
    CAP_GRANT, CAP_READ, CAP_WRITE, EVT_PROC_EXIT, EVT_READABLE, EVT_SIGNAL, IPC_OP_CALL,
    IPC_OP_REPLY, IPC_OP_REPLY_RECV, IPC_OP_SEND, PCI_CTRL_ENABLE_BUS_MASTER, PROT_EXEC,
    PROT_LAZY, PROT_NONE, PROT_READ, PROT_WRITE, Q4RD_ENTRY_SIZE, Q4RD_HEADER_SIZE, Q4RD_MAGIC,
    Q4RD_MAX_ENTRIES, Q4RD_VERSION, SpawnArgs, SYS_ARG_ECHO, SYS_ASPACE_CREATE, SYS_ASPACE_MAP,
    SYS_ASPACE_UNMAP, SYS_CAP_CLOSE, SYS_CAP_MINT, SYS_DEVICE_MAP_MMIO, SYS_DMA_ALLOC,
    SYS_DMA_FREE, SYS_EP_CREATE, SYS_EXIT, SYS_EXIT_GROUP, SYS_FREE_FRAMES, SYS_FUTEX_WAIT,
    SYS_GET_ARGS, SYS_GET_BOOT_INFO, SYS_GET_PRIORITY, SYS_GET_SWITCH_COUNT, SYS_GET_TIME,
    SYS_GET_TLS, SYS_IPC_OP, SYS_MMAP, SYS_MPROTECT, SYS_MUNMAP, SYS_PCI_BIND_DQ,
    SYS_PCI_CFG_CTRL, SYS_PCI_CONFIG_READ, SYS_PCI_ENUM, SYS_SET_TLS, SYS_SHM_CREATE, SYS_SHM_MAP,
    SYS_SHM_UNMAP, SYS_SIGNAL, SYS_SLEEP, SYS_SPAWN, SYS_THREAD_CREATE, SYS_THREAD_START,
    SYS_UNTYPED_RETYPE, SYS_WAITPID, SYS_WAITSET_CREATE, SYS_WAITSET_CTL, SYS_WAITSET_WAIT,
    SYS_WRITE, SYS_YIELD, USER_BOOT_MAGIC, UserBootInfo, UserIpcMsg, UserPciDeviceInfo,
    UserWaitEvent, WAIT_KIND_ENDPOINT, WAIT_KIND_PROCESS, WAIT_KIND_SIGNAL, WAITSET_CTL_ADD,
    WAITSET_CTL_DEL,
};

const USER_CODE_BASE: u64 = 0x8000_0000;
const USER_KERNEL_PROBE: u64 = 0xFFFF_8000_0000_0000;

#[repr(C, align(16))]
struct TcbPair {
    self_ptr: u64,
    tag: u64,
}

static WORKER_STATE_PTR: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static SEC4_EP_SRV_CAP: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(u64::MAX);
static SEC4_BDF_ARG: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static SEC4_PRIO_DURING: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static SEC4_PRIO_AFTER: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static SEC4_UNAUTH_PCI: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static SEC4_SHM_READ: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

extern "C" fn sec4_ipc_worker() -> ! {
    use core::sync::atomic::Ordering;
    let ep_srv = SEC4_EP_SRV_CAP.load(Ordering::Acquire);
    let bdf = SEC4_BDF_ARG.load(Ordering::Acquire);

    // Unprivileged worker thread lacks DeviceMap/Io caps: PCI_CFG_CTRL must return EACCES.
    let unauth = unsafe { syscall4(SYS_PCI_CFG_CTRL, bdf, PCI_CTRL_ENABLE_BUS_MASTER, 0, 0) };
    SEC4_UNAUTH_PCI.store(unauth, Ordering::Release);

    let mut req_buf = [0u8; 256];
    let mut recv_msg = UserIpcMsg::zeroed();
    recv_msg.data_ptr = req_buf.as_mut_ptr() as u64;
    recv_msg.data_cap = req_buf.len() as u32;
    recv_msg.reply_token = 0;

    if unsafe {
        syscall6(
            SYS_IPC_OP,
            IPC_OP_REPLY_RECV,
            ep_srv,
            &mut recv_msg as *mut UserIpcMsg as u64,
            0,
            0,
            0,
        )
    } != 0
    {
        sys_exit(91);
    }
    if recv_msg.badge != 0x4242_CAFE || recv_msg.cap_count != 1 || recv_msg.reply_token == 0 {
        sys_exit(92);
    }

    // Priority Inheritance: main (prio=8) called into worker (base prio=12) -> must be boosted <= 8.
    let p_during = unsafe { syscall4(SYS_GET_PRIORITY, 0, 0, 0, 0) };
    SEC4_PRIO_DURING.store(p_during, Ordering::Release);

    // Subrange SHM mapping of page 2 from transferred ShmHandle cap (READ-only).
    let shm_cap = recv_msg.caps[0];
    let v_w = unsafe { syscall6(SYS_SHM_MAP, shm_cap, 0, 0, 2, 1, 0) };
    if errno::is_err(v_w) {
        sys_exit(93);
    }
    let val = unsafe { core::ptr::read_volatile(v_w as *const u64) };
    SEC4_SHM_READ.store(val, Ordering::Release);
    if unsafe { syscall4(SYS_SHM_UNMAP, shm_cap, 0, 0, 0) } != 0 {
        sys_exit(94);
    }
    let _ = unsafe { syscall4(SYS_CAP_CLOSE, shm_cap, 0, 0, 0) };

    let mut ack = [0u8; 16];
    ack[..4].copy_from_slice(&req_buf[..4]);
    ack[4..8].copy_from_slice(&0x5245_504Cu32.to_le_bytes()); // "REPL"
    let mut rep = UserIpcMsg::zeroed();
    rep.data_ptr = ack.as_ptr() as u64;
    rep.data_len = ack.len() as u32;
    rep.reply_token = recv_msg.reply_token;
    if unsafe { syscall6(SYS_IPC_OP, IPC_OP_REPLY, 0, &rep as *const UserIpcMsg as u64, 0, 0, 0) } != 0 {
        sys_exit(95);
    }

    // After REPLY, worker's base priority (12) must be restored cleanly.
    let p_after = unsafe { syscall4(SYS_GET_PRIORITY, 0, 0, 0, 0) };
    SEC4_PRIO_AFTER.store(p_after, Ordering::Release);

    // Close sole CAP_READ cap so main's subsequent SEND detects -EPIPE.
    if unsafe { syscall4(SYS_CAP_CLOSE, ep_srv, 0, 0, 0) } != 0 {
        sys_exit(96);
    }
    sys_exit(55);
}

extern "C" fn clone_vm_worker() -> ! {
    let mut worker_tcb = TcbPair {
        self_ptr: 0,
        tag: 0xABCD_1234_5678_9999,
    };
    worker_tcb.self_ptr = &worker_tcb as *const TcbPair as u64;
    if unsafe { syscall4(SYS_SET_TLS, worker_tcb.self_ptr, 0, 0, 0) } != 0 {
        sys_exit(11);
    }
    let child_page = unsafe { syscall4(SYS_MMAP, 0, 4096, PROT_READ | PROT_WRITE, 0) };
    if child_page == u64::MAX {
        sys_exit(12);
    }
    unsafe {
        core::ptr::write_volatile(child_page as *mut u64, 0xFACE_B00C_4242_7777);
    }
    sys_yield();
    let fs0: u64;
    let fs8: u64;
    unsafe {
        core::arch::asm!(
            "mov {}, fs:[0]",
            "mov {}, fs:[8]",
            out(reg) fs0,
            out(reg) fs8,
            options(nostack, readonly),
        );
    }
    let st_ptr = WORKER_STATE_PTR.load(core::sync::atomic::Ordering::Acquire) as *mut u64;
    unsafe {
        core::ptr::write_volatile(st_ptr.add(1), child_page);
        core::ptr::write_volatile(st_ptr.add(2), fs0);
        core::ptr::write_volatile(st_ptr.add(3), fs8);
        core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
        core::ptr::write_volatile(st_ptr.add(0), 1);
    }
    sys_exit(77);
}

fn put_u16(buf: &mut [u8], off: usize, v: u16) {
    buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_u32(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_u64(buf: &mut [u8], off: usize, v: u64) {
    buf[off..off + 8].copy_from_slice(&v.to_le_bytes());
}

fn put_phdr(
    buf: &mut [u8],
    idx: usize,
    p_type: u32,
    p_flags: u32,
    offset: u64,
    vaddr: u64,
    filesz: u64,
    memsz: u64,
    align: u64,
) {
    let base = 64 + idx * 56;
    put_u32(buf, base, p_type);
    put_u32(buf, base + 4, p_flags);
    put_u64(buf, base + 8, offset);
    put_u64(buf, base + 16, vaddr);
    put_u64(buf, base + 24, vaddr);
    put_u64(buf, base + 32, filesz);
    put_u64(buf, base + 40, memsz);
    put_u64(buf, base + 48, align);
}

fn populate_pie_tls_elf(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        *b = 0;
    }
    // ELF64 Header (ET_DYN = 3, EM_X86_64 = 0x3E)
    buf[0..4].copy_from_slice(&[0x7F, b'E', b'L', b'F']);
    buf[4] = 2;
    buf[5] = 1;
    buf[6] = 1;
    put_u16(buf, 16, 3);
    put_u16(buf, 18, 0x3E);
    put_u32(buf, 20, 1);
    put_u64(buf, 24, 0x0200); // e_entry
    put_u64(buf, 32, 64); // e_phoff
    put_u16(buf, 52, 64);
    put_u16(buf, 54, 56);
    put_u16(buf, 56, 4);

    // 4 Program Headers: RX PT_LOAD, RW PT_LOAD, PT_DYNAMIC, PT_TLS
    put_phdr(buf, 0, 1, 5, 0, 0, 0x0300, 0x0300, 0x1000);
    put_phdr(buf, 1, 1, 6, 0x1000, 0x1000, 0x0200, 0x0200, 0x1000);
    put_phdr(buf, 2, 2, 4, 0x1040, 0x1040, 64, 64, 8);
    put_phdr(buf, 3, 7, 4, 0x1100, 0x1100, 8, 16, 16);

    // .dynamic: DT_RELA=7, DT_RELASZ=8, DT_RELAENT=9, DT_NULL=0
    put_u64(buf, 0x1040, 7);
    put_u64(buf, 0x1048, 0x1080);
    put_u64(buf, 0x1050, 8);
    put_u64(buf, 0x1058, 24);
    put_u64(buf, 0x1060, 9);
    put_u64(buf, 0x1068, 24);
    put_u64(buf, 0x1070, 0);
    put_u64(buf, 0x1078, 0);

    // Elf64Rela at 0x1080: patch [0x1000] = pie_slide + 0x0280 (R_X86_64_RELATIVE = 8)
    put_u64(buf, 0x1080, 0x1000);
    put_u64(buf, 0x1088, 8);
    put_u64(buf, 0x1090, 0x0280);

    // PT_TLS .tdata initializer at 0x1100 (8 bytes; remaining 8 bytes are .tbss=0)
    put_u64(buf, 0x1100, 0x1122_3344_5566_7788);

    // Target helper at 0x0280: mov eax, 0x33; ret
    buf[0x0280..0x0286].copy_from_slice(&[0xB8, 0x33, 0x00, 0x00, 0x00, 0xC3]);

    // Entry at 0x0200: check DT_RELA relocated helper + %fs:0 self-ptr + .tdata + .tbss == 0 -> exit(99)
    let code: [u8; 96] = [
        0x48, 0x31, 0xDB,                                           // xor rbx, rbx
        0x48, 0x8B, 0x05, 0xF6, 0x0D, 0x00, 0x00,                   // mov rax, [rip + 0x0DF6] (0x1000)
        0xFF, 0xD0,                                                 // call rax
        0x48, 0x35, 0x33, 0x00, 0x00, 0x00,                         // xor rax, 0x33
        0x48, 0x09, 0xC3,                                           // or rbx, rax
        0x64, 0x48, 0x8B, 0x04, 0x25, 0x00, 0x00, 0x00, 0x00,       // mov rax, fs:[0]
        0x48, 0x8B, 0x08,                                           // mov rcx, [rax]
        0x48, 0x31, 0xC1,                                           // xor rcx, rax
        0x48, 0x09, 0xCB,                                           // or rbx, rcx
        0x64, 0x48, 0x8B, 0x04, 0x25, 0xF0, 0xFF, 0xFF, 0xFF,       // mov rax, fs:[-16]
        0x48, 0xB9, 0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, // mov rcx, 0x1122334455667788
        0x48, 0x31, 0xC8,                                           // xor rax, rcx
        0x48, 0x09, 0xC3,                                           // or rbx, rax
        0x64, 0x48, 0x8B, 0x04, 0x25, 0xF8, 0xFF, 0xFF, 0xFF,       // mov rax, fs:[-8]
        0x48, 0x09, 0xC3,                                           // or rbx, rax
        0x48, 0x85, 0xDB,                                           // test rbx, rbx
        0xBF, 0x63, 0x00, 0x00, 0x00,                               // mov edi, 99
        0xB8, 0x01, 0x00, 0x00, 0x00,                               // mov eax, 1
        0x0F, 0x45, 0xF8,                                           // cmovnz edi, eax
        0x31, 0xC0,                                                 // xor eax, eax (SYS_EXIT = 0)
        0x0F, 0x05,                                                 // syscall
    ];
    buf[0x0200..0x0200 + code.len()].copy_from_slice(&code);
}

#[inline(always)]
unsafe fn syscall4(num: u64, a1: u64, a2: u64, a3: u64, a4: u64) -> u64 {
    syscall6(num, a1, a2, a3, a4, 0, 0)
}

#[inline(always)]
unsafe fn syscall6(
    num: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    a4: u64,
    a5: u64,
    a6: u64,
) -> u64 {
    let ret: u64;
    core::arch::asm!(
        "syscall",
        inlateout("rax") num => ret,
        in("rdi") a1,
        in("rsi") a2,
        in("rdx") a3,
        in("r10") a4,
        inlateout("r8") a5 => _,
        inlateout("r9") a6 => _,
        out("rcx") _,
        out("r11") _,
        options(nostack),
    );
    ret
}

fn sys_write(msg: &[u8]) {
    unsafe {
        let _ = syscall4(SYS_WRITE, msg.as_ptr() as u64, msg.len() as u64, 0, 0);
    }
}

fn sys_yield() {
    unsafe {
        let _ = syscall4(SYS_YIELD, 0, 0, 0, 0);
    }
}

fn sys_exit(code: u64) -> ! {
    unsafe {
        let _ = syscall4(SYS_EXIT, code, 0, 0, 0);
    }
    loop {
        core::hint::spin_loop();
    }
}

fn sys_spawn(elf: &[u8]) -> Result<u64, u64> {
    let mut port_out: u64 = u64::MAX;
    let ret = unsafe {
        syscall4(
            SYS_SPAWN,
            elf.as_ptr() as u64,
            elf.len() as u64,
            0,
            &mut port_out as *mut u64 as u64,
        )
    };
    if ret == u64::MAX || ret == u64::MAX - 1 || ret == u64::MAX - 2 || port_out == u64::MAX {
        Err(ret)
    } else {
        Ok(ret)
    }
}

fn find_q4rd_entry(name: &[u8]) -> Option<&'static [u8]> {
    let hdr = unsafe { core::slice::from_raw_parts(USER_INITRD_BASE as *const u8, Q4RD_HEADER_SIZE) };
    if hdr[0..4] != Q4RD_MAGIC {
        return None;
    }
    let version = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    let count = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as usize;
    let total_size = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]) as usize;
    if version != Q4RD_VERSION || count == 0 || count > Q4RD_MAX_ENTRIES || total_size < Q4RD_HEADER_SIZE {
        return None;
    }

    let archive = unsafe { core::slice::from_raw_parts(USER_INITRD_BASE as *const u8, total_size) };
    for i in 0..count {
        let base = Q4RD_HEADER_SIZE + i * Q4RD_ENTRY_SIZE;
        if base + Q4RD_ENTRY_SIZE > total_size {
            return None;
        }
        let ename = &archive[base..base + 32];
        let elen = ename.iter().position(|&b| b == 0).unwrap_or(32);
        if &ename[..elen] == name {
            let off = u32::from_le_bytes([
                archive[base + 32],
                archive[base + 33],
                archive[base + 34],
                archive[base + 35],
            ]) as usize;
            let sz = u32::from_le_bytes([
                archive[base + 36],
                archive[base + 37],
                archive[base + 38],
                archive[base + 39],
            ]) as usize;
            if off <= total_size && sz <= total_size - off {
                return Some(&archive[off..off + sz]);
            }
            return None;
        }
    }
    None
}

fn write_u64(mut n: u64) {
    let mut buf = [0u8; 20];
    let mut i = 20;
    if n == 0 {
        sys_write(b"0");
        return;
    }
    while n > 0 {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    sys_write(&buf[i..]);
}

fn fail(msg: &[u8]) -> ! {
    sys_write(b"FATAL: ABI ");
    sys_write(msg);
    sys_write(b"\n");
    sys_exit(1);
}

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    sys_write(b"[abi_init] Ring 3 kernel ABI self-test starting...\n");

    let spin_elf = find_q4rd_entry(b"spin").unwrap_or_else(|| fail(b"missing spin ELF"));
    let exit_elf = find_q4rd_entry(b"exit_test").unwrap_or_else(|| fail(b"missing exit_test ELF"));

    // 1. تشغيل مهام spin المرافقة لاختبار حفظ السجلات عبر التبديل وSMP
    if sys_spawn(spin_elf).is_err() || sys_spawn(spin_elf).is_err() {
        fail(b"spawn spin failed");
    }

    // 2. فحص ترجمة المعاملات الأربعة عبر SYS_ARG_ECHO (rax, rdi, rsi, rdx, r10)
    let a1 = 0x1122_3344_5566_7788u64;
    let a2 = 0x99AA_BBCC_DDEE_FF00u64;
    let a3 = 0xCAFE_BABE_DEAD_BEEFu64;
    let a4 = 0x0123_4567_89AB_CDEFu64;
    let expected = a1 ^ a2.rotate_left(1) ^ a3.rotate_left(2) ^ a4.rotate_left(3);
    let got = unsafe { syscall4(SYS_ARG_ECHO, a1, a2, a3, a4) };
    if got != expected {
        fail(b"arg_echo mismatch");
    }

    // 3. فحص تبديل السياق الفعلي عبر SYS_YIELD + SYS_GET_SWITCH_COUNT
    let before_sw = unsafe { syscall4(SYS_GET_SWITCH_COUNT, 0, 0, 0, 0) };
    for _ in 0..1000 {
        sys_yield();
    }
    let after_sw = unsafe { syscall4(SYS_GET_SWITCH_COUNT, 0, 0, 0, 0) };
    if after_sw <= before_sw {
        fail(b"switch count did not advance");
    }

    // 4. اختبار الساعة والغفوة الموقوتة والـ Futex timeout ومعلومات الإقلاع وDemand Paging
    let t0 = unsafe { syscall4(SYS_GET_TIME, 0, 0, 0, 0) };
    let slp = unsafe { syscall4(SYS_SLEEP, 25_000_000, 0, 0, 0) };
    let t1 = unsafe { syscall4(SYS_GET_TIME, 0, 0, 0, 0) };
    if slp != 0 || t1 <= t0 || (t1 - t0) < 10_000_000 {
        fail(b"get_time or sleep failed");
    }

    let futex_word: u32 = 42;
    let ft = unsafe {
        syscall4(
            SYS_FUTEX_WAIT,
            &futex_word as *const u32 as u64,
            42,
            20_000_000,
            0,
        )
    };
    if ft != qet4_abi::errno::err(qet4_abi::errno::ETIMEDOUT) {
        fail(b"futex timeout mismatch");
    }

    let mut binfo = UserBootInfo::zeroed();
    let bi_ret = unsafe { syscall4(SYS_GET_BOOT_INFO, &mut binfo as *mut UserBootInfo as u64, 0, 0, 0) };
    if bi_ret != 0
        || binfo.magic != USER_BOOT_MAGIC
        || binfo.cpu_count == 0
        || binfo.usable_ram_bytes == 0
        || binfo.initrd_base != USER_INITRD_BASE
    {
        fail(b"get_boot_info mismatch");
    }

    // اختبار Demand Paging (PROT_LAZY) + تقسيم التخصيص (middle split munmap)
    let lazy_ptr = unsafe { syscall4(SYS_MMAP, 0, 3 * 4096, PROT_READ | PROT_WRITE | PROT_LAZY, 0) };
    if lazy_ptr == u64::MAX {
        fail(b"lazy mmap failed");
    }
    unsafe {
        core::ptr::write_volatile((lazy_ptr + 4096 + 64) as *mut u64, 0xA5A5_5A5A_1234_5678);
        if core::ptr::read_volatile((lazy_ptr + 4096 + 64) as *const u64) != 0xA5A5_5A5A_1234_5678 {
            fail(b"lazy page r/w mismatch");
        }
        core::ptr::write_volatile((lazy_ptr + 64) as *mut u64, 0x1111_2222_3333_4444);
        core::ptr::write_volatile((lazy_ptr + 2 * 4096 + 64) as *mut u64, 0x9999_8888_7777_6666);
    }
    if unsafe { syscall4(SYS_MUNMAP, lazy_ptr + 4096, 4096, 0, 0) } != 0 {
        fail(b"middle split munmap failed");
    }
    if unsafe { syscall4(SYS_MUNMAP, lazy_ptr, 4096, 0, 0) } != 0
        || unsafe { syscall4(SYS_MUNMAP, lazy_ptr + 2 * 4096, 4096, 0, 0) } != 0
    {
        fail(b"split fragment munmap failed");
    }

    if unsafe { syscall4(SYS_GET_ARGS, 0, 0, 0, 0) } != 0 {
        fail(b"unexpected root args");
    }

    // اختبار الاندماج التلقائي للمناطق (VMA Coalescing) ثم تحريرها دفعة واحدة
    let c1 = unsafe { syscall4(SYS_MMAP, 0, 4096, PROT_READ | PROT_WRITE, 0) };
    let c2 = unsafe { syscall4(SYS_MMAP, c1 + 4096, 4096, PROT_READ | PROT_WRITE, 0) };
    if c1 == u64::MAX || c2 != c1 + 4096 {
        fail(b"coalesce mmap mismatch");
    }
    if unsafe { syscall4(SYS_MUNMAP, c1, 2 * 4096, 0, 0) } != 0 {
        fail(b"coalesced munmap failed");
    }

    // ── Section 2 Self-Tests ────────────────────────────────────────────────
    // (A) Untyped Isolation + SYS_ASPACE_CREATE + SYS_ASPACE_MAP/UNMAP + W^X
    let stage_vaddr = 0x8200_0000u64;
    if unsafe { syscall4(SYS_ASPACE_MAP, 0, stage_vaddr, 0x100_0000, PROT_READ | PROT_WRITE) } != u64::MAX {
        fail(b"aspace_map accepted non-untyped frame");
    }
    let u_phys0 = unsafe { syscall4(SYS_UNTYPED_RETYPE, 0, 0, 2, 0) };
    if u_phys0 == u64::MAX || (u_phys0 & 0xFFF) != 0 {
        fail(b"untyped retype failed");
    }
    let u_phys1 = u_phys0 + 4096;
    if unsafe { syscall4(SYS_ASPACE_MAP, 0, stage_vaddr, u_phys0, PROT_WRITE | PROT_EXEC) } != u64::MAX
        || unsafe { syscall4(SYS_ASPACE_MAP, 0, stage_vaddr, u_phys0, 0) } != u64::MAX
        || unsafe { syscall4(SYS_ASPACE_MAP, 0, USER_KERNEL_PROBE, u_phys0, PROT_READ) } != u64::MAX
    {
        fail(b"aspace_map W^X or range check failed");
    }
    if unsafe { syscall4(SYS_ASPACE_MAP, 0, stage_vaddr, u_phys0, PROT_READ | PROT_WRITE) } != 0 {
        fail(b"staging aspace_map failed");
    }
    if unsafe { syscall4(SYS_MUNMAP, stage_vaddr, 4096, 0, 0) } != u64::MAX {
        fail(b"munmap wrongly accepted PROT_UNTYPED");
    }
    unsafe {
        // mov edi, 42; xor eax, eax (SYS_EXIT); syscall
        let p = stage_vaddr as *mut u8;
        let stub: [u8; 9] = [0xBF, 42, 0x00, 0x00, 0x00, 0x31, 0xC0, 0x0F, 0x05];
        core::ptr::copy_nonoverlapping(stub.as_ptr(), p, stub.len());
    }
    if unsafe { syscall4(SYS_ASPACE_UNMAP, 0, stage_vaddr, 0, 0) } != 0
        || unsafe { syscall4(SYS_ASPACE_UNMAP, 0, stage_vaddr, 0, 0) } != u64::MAX
    {
        fail(b"aspace_unmap failed");
    }

    let custom_cr3 = unsafe { syscall4(SYS_ASPACE_CREATE, 0, 0, 0, 0) };
    if custom_cr3 == u64::MAX {
        fail(b"aspace_create failed");
    }
    if unsafe { syscall4(SYS_ASPACE_MAP, custom_cr3, USER_CODE_BASE, u_phys0, PROT_READ | PROT_EXEC) } != 0
        || unsafe { syscall4(SYS_ASPACE_MAP, custom_cr3, USER_CODE_BASE, u_phys1, PROT_READ) } != u64::MAX
        || unsafe { syscall4(SYS_ASPACE_MAP, custom_cr3, USER_CODE_BASE + 0x2000, u_phys1, PROT_READ | PROT_WRITE) } != 0
    {
        fail(b"custom aspace_map failed");
    }
    let custom_pid = unsafe { syscall4(SYS_THREAD_CREATE, custom_cr3, 8, 0, 0) };
    if custom_pid == u64::MAX
        || unsafe { syscall4(SYS_THREAD_START, custom_pid, USER_CODE_BASE, USER_CODE_BASE + 0x2FF0, 0) } != 0
    {
        fail(b"custom thread_create/start failed");
    }
    let custom_w = unsafe { syscall4(SYS_WAITPID, custom_pid, 0, 0, 0) };
    if (custom_w >> 8) != 42 {
        fail(b"custom userspace loader exit mismatch");
    }

    // (B) Per-thread TLS (IA32_FS_BASE) + Thread-Group (CLONE_VM) + SYS_EXIT_GROUP
    let mut main_tcb = TcbPair {
        self_ptr: 0,
        tag: 0xDEAD_BEEF_CAFE_0001,
    };
    main_tcb.self_ptr = &main_tcb as *const TcbPair as u64;
    if unsafe { syscall4(SYS_SET_TLS, 0x1000, 0, 0, 0) } != u64::MAX
        || unsafe { syscall4(SYS_SET_TLS, main_tcb.self_ptr, 0, 0, 0) } != 0
        || unsafe { syscall4(SYS_GET_TLS, 0, 0, 0, 0) } != main_tcb.self_ptr
    {
        fail(b"set_tls/get_tls failed");
    }
    for _ in 0..10 { sys_yield(); }
    let m_fs0: u64;
    let m_fs8: u64;
    unsafe {
        core::arch::asm!(
            "mov {}, fs:[0]",
            "mov {}, fs:[8]",
            out(reg) m_fs0,
            out(reg) m_fs8,
            options(nostack, readonly),
        );
    }
    if m_fs0 != main_tcb.self_ptr || m_fs8 != 0xDEAD_BEEF_CAFE_0001 {
        fail(b"main tls fs_base mismatch after switch");
    }

    let shm_state = unsafe { syscall4(SYS_MMAP, 0, 4096, PROT_READ | PROT_WRITE, 0) };
    let tstack = unsafe { syscall4(SYS_MMAP, 0, 8192, PROT_READ | PROT_WRITE, 0) };
    if shm_state == u64::MAX || tstack == u64::MAX {
        fail(b"thread group mmap failed");
    }
    WORKER_STATE_PTR.store(shm_state, core::sync::atomic::Ordering::Release);
    let sibling_pid = unsafe { syscall4(SYS_THREAD_CREATE, 0, 8, 0, 0) };
    if sibling_pid == u64::MAX
        || unsafe {
            syscall4(
                SYS_THREAD_START,
                sibling_pid,
                clone_vm_worker as *const () as u64,
                tstack + 8192 - 8,
                0,
            )
        } != 0
    {
        fail(b"sibling thread start failed");
    }
    let sib_w = unsafe { syscall4(SYS_WAITPID, sibling_pid, 0, 0, 0) };
    if (sib_w >> 8) != 77 {
        fail(b"sibling waitpid exit mismatch");
    }
    let m2_fs0: u64;
    let m2_fs8: u64;
    unsafe {
        let st_ptr = shm_state as *const u64;
        let done = core::ptr::read_volatile(st_ptr.add(0));
        let child_page = core::ptr::read_volatile(st_ptr.add(1));
        let w_fs0 = core::ptr::read_volatile(st_ptr.add(2));
        let w_fs8 = core::ptr::read_volatile(st_ptr.add(3));
        if done != 1 || w_fs0 == 0 || w_fs0 == main_tcb.self_ptr || w_fs8 != 0xABCD_1234_5678_9999 {
            fail(b"worker TLS isolation failed");
        }
        if core::ptr::read_volatile(child_page as *const u64) != 0xFACE_B00C_4242_7777 {
            fail(b"shared CLONE_VM mmap invisible in sibling");
        }
        if syscall4(SYS_MUNMAP, child_page, 4096, 0, 0) != 0
            || syscall4(SYS_MUNMAP, shm_state, 4096, 0, 0) != 0
            || syscall4(SYS_MUNMAP, tstack, 8192, 0, 0) != 0
        {
            fail(b"thread group munmap failed");
        }
        core::arch::asm!(
            "mov {}, fs:[0]",
            "mov {}, fs:[8]",
            out(reg) m2_fs0,
            out(reg) m2_fs8,
            options(nostack, readonly),
        );
    }
    if unsafe { syscall4(SYS_GET_TLS, 0, 0, 0, 0) } != main_tcb.self_ptr
        || m2_fs0 != main_tcb.self_ptr
        || m2_fs8 != 0xDEAD_BEEF_CAFE_0001
        || unsafe { syscall4(SYS_SET_TLS, 0, 0, 0, 0) } != 0
    {
        fail(b"main TLS corrupted after sibling thread exit");
    }

    // SYS_EXIT_GROUP termination across sibling threads
    let tg_phys0 = unsafe { syscall4(SYS_UNTYPED_RETYPE, 0, 0, 2, 0) };
    if tg_phys0 == u64::MAX {
        fail(b"exit_group untyped retype failed");
    }
    let tg_phys1 = tg_phys0 + 4096;
    if unsafe { syscall4(SYS_ASPACE_MAP, 0, stage_vaddr, tg_phys0, PROT_READ | PROT_WRITE) } != 0 {
        fail(b"exit_group stage map failed");
    }
    unsafe {
        let p = stage_vaddr as *mut u8;
        // Stub A (+0): mov eax, SYS_YIELD; syscall; jmp -9
        let stub_a: [u8; 9] = [0xB8, SYS_YIELD as u8, 0x00, 0x00, 0x00, 0x0F, 0x05, 0xEB, 0xF7];
        // Stub B (+64): mov edi, 55; mov eax, SYS_EXIT_GROUP; syscall
        let stub_b: [u8; 12] = [0xBF, 55, 0x00, 0x00, 0x00, 0xB8, SYS_EXIT_GROUP as u8, 0x00, 0x00, 0x00, 0x0F, 0x05];
        core::ptr::copy_nonoverlapping(stub_a.as_ptr(), p, stub_a.len());
        core::ptr::copy_nonoverlapping(stub_b.as_ptr(), p.add(64), stub_b.len());
    }
    if unsafe { syscall4(SYS_ASPACE_UNMAP, 0, stage_vaddr, 0, 0) } != 0 {
        fail(b"exit_group stage unmap failed");
    }
    let tg_cr3 = unsafe { syscall4(SYS_ASPACE_CREATE, 0, 0, 0, 0) };
    if tg_cr3 == u64::MAX
        || unsafe { syscall4(SYS_ASPACE_MAP, tg_cr3, USER_CODE_BASE, tg_phys0, PROT_READ | PROT_EXEC) } != 0
        || unsafe { syscall4(SYS_ASPACE_MAP, tg_cr3, USER_CODE_BASE + 0x2000, tg_phys1, PROT_READ | PROT_WRITE) } != 0
    {
        fail(b"exit_group child aspace map failed");
    }
    let tg_pa = unsafe { syscall4(SYS_THREAD_CREATE, tg_cr3, 8, 0, 0) };
    let tg_pb = unsafe { syscall4(SYS_THREAD_CREATE, tg_cr3, 8, 0, 0) };
    if tg_pa == u64::MAX
        || tg_pb == u64::MAX
        || unsafe { syscall4(SYS_THREAD_START, tg_pa, USER_CODE_BASE, USER_CODE_BASE + 0x27F8, 0) } != 0
    {
        fail(b"exit_group thread A start failed");
    }
    for _ in 0..5 { sys_yield(); }
    if unsafe { syscall4(SYS_THREAD_START, tg_pb, USER_CODE_BASE + 64, USER_CODE_BASE + 0x2FF8, 0) } != 0 {
        fail(b"exit_group thread B start failed");
    }
    let wa = unsafe { syscall4(SYS_WAITPID, tg_pa, 0, 0, 0) };
    let wb = unsafe { syscall4(SYS_WAITPID, tg_pb, 0, 0, 0) };
    if (wa >> 8) != 55 || (wb >> 8) != 55 {
        fail(b"exit_group waitpid mismatch");
    }

    // (C) ET_DYN PIE + ASLR + DT_RELA R_X86_64_RELATIVE + PT_TLS Spawn
    let pie_buf_addr = unsafe { syscall4(SYS_MMAP, 0, 8192, PROT_READ | PROT_WRITE, 0) };
    if pie_buf_addr == u64::MAX {
        fail(b"pie buffer mmap failed");
    }
    let pie_slice = unsafe { core::slice::from_raw_parts_mut(pie_buf_addr as *mut u8, 0x1200) };
    populate_pie_tls_elf(pie_slice);
    if let Ok(warmup_pie) = sys_spawn(pie_slice) {
        let _ = unsafe { syscall4(SYS_WAITPID, warmup_pie, 0, 0, 0) };
    } else {
        fail(b"warmup PIE spawn failed");
    }
    let _ = unsafe { syscall4(SYS_SLEEP, 20_000_000, 0, 0, 0) };
    let f_pie0 = unsafe { syscall4(SYS_FREE_FRAMES, 0, 0, 0, 0) };
    for _ in 0..3 {
        match sys_spawn(pie_slice) {
            Ok(pid) => {
                let w = unsafe { syscall4(SYS_WAITPID, pid, 0, 0, 0) };
                if (w >> 8) != 99 {
                    fail(b"PIE DT_RELA / PT_TLS runtime check failed");
                }
            }
            Err(_) => fail(b"spawn ET_DYN PIE ELF failed"),
        }
    }
    let _ = unsafe { syscall4(SYS_SLEEP, 20_000_000, 0, 0, 0) };
    let f_pie1 = unsafe { syscall4(SYS_FREE_FRAMES, 0, 0, 0, 0) };
    sys_write(b"[abi_init] PIE+PT_TLS frames f0=");
    write_u64(f_pie0);
    sys_write(b" f1=");
    write_u64(f_pie1);
    sys_write(b"\n");
    if f_pie0.abs_diff(f_pie1) > 4 {
        fail(b"PIE PT_TLS spawn leaked frames");
    }
    if unsafe { syscall4(SYS_MUNMAP, pie_buf_addr, 8192, 0, 0) } != 0 {
        fail(b"pie buffer munmap failed");
    }

    // اختبار تمرير SpawnArgs عند إطلاق عملية
    let argv_bytes = b"exit_test\0--ok\0";
    let envp_bytes = b"QET4=1\0";
    let sargs = SpawnArgs {
        argv_ptr: argv_bytes.as_ptr() as u64,
        argv_len: argv_bytes.len() as u64,
        envp_ptr: envp_bytes.as_ptr() as u64,
        envp_len: envp_bytes.len() as u64,
    };
    let mut sp_port: u64 = u64::MAX;
    let sp_pid = unsafe {
        syscall4(
            SYS_SPAWN,
            exit_elf.as_ptr() as u64,
            exit_elf.len() as u64,
            &sargs as *const SpawnArgs as u64,
            &mut sp_port as *mut u64 as u64,
        )
    };
    if sp_pid == u64::MAX || sp_pid >= u64::MAX - 3 || sp_port == u64::MAX {
        fail(b"spawn with args failed");
    }
    let _ = unsafe { syscall4(SYS_WAITPID, sp_pid, 0, 0, 0) };

    // 4.5 اختبارات القسم 3: 6-arg ABI + PCI Enum/Config + حماية MMIO + DMA/DQ 5-arg
    let (e1, e2, e3, e4, e5, e6) = (
        0x1111_2222_3333_4444u64,
        0x5555_6666_7777_8888u64,
        0x9999_AAAA_BBBB_CCCCu64,
        0xDDDD_EEEE_FFFF_0001u64,
        0x0123_4567_89AB_CDEFu64,
        0xFEDC_BA98_7654_3210u64,
    );
    let expected_echo = e1
        ^ e2.rotate_left(1)
        ^ e3.rotate_left(2)
        ^ e4.rotate_left(3)
        ^ e5.rotate_left(4)
        ^ e6.rotate_left(5);
    if unsafe { syscall6(SYS_ARG_ECHO, e1, e2, e3, e4, e5, e6) } != expected_echo {
        fail(b"6-arg SYS_ARG_ECHO mismatch");
    }

    let pci_cnt = unsafe { syscall4(SYS_PCI_ENUM, 0, 0, 0, 0) };
    if pci_cnt == u64::MAX || pci_cnt == 0 {
        fail(b"SYS_PCI_ENUM returned no PCI devices");
    }
    let mut first_dev = UserPciDeviceInfo::zeroed();
    if unsafe {
        syscall4(
            SYS_PCI_ENUM,
            0,
            &mut first_dev as *mut UserPciDeviceInfo as u64,
            0,
            0,
        )
    } != 0
    {
        fail(b"SYS_PCI_ENUM info fetch failed");
    }
    if first_dev.vendor_id == 0xFFFF || first_dev.vendor_id == 0 {
        fail(b"SYS_PCI_ENUM returned invalid vendor_id");
    }
    let packed_bdf = ((first_dev.bus as u64) << 21)
        | ((first_dev.device as u64) << 16)
        | ((first_dev.func as u64) << 8);
    let cfg0 = unsafe { syscall4(SYS_PCI_CONFIG_READ, packed_bdf, 0, 0, 0) };
    let expected_id = (first_dev.vendor_id as u64) | ((first_dev.device_id as u64) << 16);
    if cfg0 != expected_id {
        fail(b"SYS_PCI_CONFIG_READ mismatch against SYS_PCI_ENUM");
    }
    // رفض ربط MMIO محمية (LAPIC 0xFEE0_0000)
    if unsafe { syscall4(SYS_DEVICE_MAP_MMIO, 0xFEE0_0000, 4096, 0x7000_0000, 0) } != u64::MAX {
        fail(b"protected LAPIC MMIO mapping must be rejected");
    }

    // إحماء جداول صفحات DMA قبل فحص عدم تسرب الإطارات
    let mut warm_phys: u64 = 0;
    let warm_virt = unsafe {
        syscall4(SYS_DMA_ALLOC, 1, &mut warm_phys as *mut u64 as u64, 0, 0)
    };
    if warm_virt == u64::MAX || warm_phys == 0 {
        fail(b"warmup SYS_DMA_ALLOC failed");
    }
    if unsafe { syscall4(SYS_DMA_FREE, warm_virt, 1, 0, 0) } != 0 {
        fail(b"warmup SYS_DMA_FREE failed");
    }

    let f_dma0 = unsafe { syscall4(SYS_FREE_FRAMES, 0, 0, 0, 0) };
    let mut dma_phys: u64 = 0;
    let dma_virt = unsafe {
        syscall4(SYS_DMA_ALLOC, 2, &mut dma_phys as *mut u64 as u64, 0, 0)
    };
    if dma_virt == u64::MAX || dma_phys == 0 || (dma_phys & 0xFFF) != 0 {
        fail(b"SYS_DMA_ALLOC failed");
    }
    let bdf_arg = ((first_dev.bus as u64) << 8)
        | ((first_dev.device as u64) << 3)
        | (first_dev.func as u64);
    if unsafe { syscall6(SYS_PCI_BIND_DQ, bdf_arg, 0, dma_phys, dma_phys + 4096, 16, 0) } != 0 {
        fail(b"5-arg SYS_PCI_BIND_DQ failed");
    }
    if unsafe { syscall4(SYS_DMA_FREE, dma_virt, 2, 0, 0) } != 0 {
        fail(b"SYS_DMA_FREE failed");
    }
    let f_dma1 = unsafe { syscall4(SYS_FREE_FRAMES, 0, 0, 0, 0) };
    if first_dev.has_iommu == 0 && f_dma0 != f_dma1 {
        fail(b"DMA alloc/free leaked physical frames");
    }
    sys_write(b"[abi_init] Sec3: 6-arg=OK pci=");
    write_u64(pci_cnt);
    sys_write(b" iommu=");
    write_u64(first_dev.has_iommu as u64);
    sys_write(b" dma_frames=");
    write_u64(f_dma0);
    sys_write(b"/");
    write_u64(f_dma1);
    sys_write(b"\n");

    // 5. فحص تحرير الإطارات بعد دورات spawn + exit + waitpid (reap pressure)
    for _ in 0..5 {
        if let Ok(warmup_pid) = sys_spawn(exit_elf) {
            let _ = unsafe { syscall4(SYS_WAITPID, warmup_pid, 0, 0, 0) };
        } else {
            fail(b"warmup spawn failed");
        }
    }
    for _ in 0..10 { sys_yield(); }
    let f0 = unsafe { syscall4(SYS_FREE_FRAMES, 0, 0, 0, 0) };

    for _ in 0..25 {
        match sys_spawn(exit_elf) {
            Ok(pid) => {
                let res = unsafe { syscall4(SYS_WAITPID, pid, 0, 0, 0) };
                if res == u64::MAX || res == u64::MAX - 1 {
                    fail(b"waitpid failed");
                }
            }
            Err(_) => fail(b"reap loop1 spawn failed"),
        }
    }
    for _ in 0..10 { sys_yield(); }
    let f1 = unsafe { syscall4(SYS_FREE_FRAMES, 0, 0, 0, 0) };

    for _ in 0..25 {
        match sys_spawn(exit_elf) {
            Ok(pid) => {
                let res = unsafe { syscall4(SYS_WAITPID, pid, 0, 0, 0) };
                if res == u64::MAX || res == u64::MAX - 1 {
                    fail(b"waitpid failed");
                }
            }
            Err(_) => fail(b"reap loop2 spawn failed"),
        }
    }
    for _ in 0..10 { sys_yield(); }
    let f2 = unsafe { syscall4(SYS_FREE_FRAMES, 0, 0, 0, 0) };

    sys_write(b"[abi_init] reap frames f0=");
    write_u64(f0);
    sys_write(b" f1=");
    write_u64(f1);
    sys_write(b" f2=");
    write_u64(f2);
    sys_write(b"\n");
    if f1.abs_diff(f2) > 4 {
        fail(b"frame leak across spawn/exit reap");
    }

    // ── Section 4 Self-Tests (OS-Ready Kernel & ABI Lock) ───────────────────
    // 4a. 128GB Canonical User VA (>4GB) + SYS_MPROTECT (RW -> RO -> RX -> PROT_NONE -> W^X reject)
    let ext_hint = 0x0000_0002_0000_0000u64; // 8 GB
    let ext_v = unsafe { syscall4(SYS_MMAP, ext_hint, 8192, PROT_READ | PROT_WRITE | PROT_LAZY, 0) };
    if ext_v != ext_hint {
        fail(b"sec4 8GB lazy mmap failed");
    }
    unsafe {
        core::ptr::write_volatile((ext_v + 8) as *mut u64, 0x1122_3344_5566_7788);
        core::ptr::write_volatile((ext_v + 4096 + 8) as *mut u64, 0x1234_ABCD_5678_9EF0);
        if core::ptr::read_volatile((ext_v + 4096 + 8) as *const u64) != 0x1234_ABCD_5678_9EF0 {
            fail(b"sec4 8GB r/w mismatch");
        }
    }
    if !errno::is_err(unsafe { syscall4(SYS_MMAP, 0x0000_0020_0000_0000, 4096, PROT_READ | PROT_WRITE, 0) }) {
        fail(b"sec4 128GB upper bound must reject");
    }
    if !errno::is_err(unsafe { syscall4(SYS_MPROTECT, ext_v, 8192, PROT_READ | PROT_WRITE | PROT_EXEC, 0) }) {
        fail(b"sec4 mprotect W^X must reject");
    }
    if unsafe { syscall4(SYS_MPROTECT, ext_v, 4096, PROT_READ, 0) } != 0
        || unsafe { syscall4(SYS_MPROTECT, ext_v, 4096, PROT_READ | PROT_EXEC, 0) } != 0
        || unsafe { syscall4(SYS_MPROTECT, ext_v, 4096, PROT_NONE, 0) } != 0
        || unsafe { syscall4(SYS_MPROTECT, ext_v, 4096, PROT_READ | PROT_WRITE, 0) } != 0
    {
        fail(b"sec4 mprotect transitions failed");
    }
    if unsafe { syscall4(SYS_MUNMAP, ext_v, 8192, 0, 0) } != 0 {
        fail(b"sec4 8GB munmap failed");
    }

    // 4b. EndpointObj + SYS_CAP_MINT (immutable badge) + SYS_IPC_OP (CALL/REPLY w/ ShmHandle + PI + EPIPE)
    let shm_cap = unsafe { syscall4(SYS_SHM_CREATE, 4, 0, 0, 0) };
    if errno::is_err(shm_cap) {
        fail(b"sec4 shm_create failed");
    }
    let v_sub = unsafe { syscall6(SYS_SHM_MAP, shm_cap, 0, 2, 1, 2, 0) }; // offset=1, pages=2
    if errno::is_err(v_sub) {
        fail(b"sec4 shm subrange map failed");
    }
    unsafe {
        core::ptr::write_volatile(v_sub as *mut u64, 0xCAFE_F00D_1111_2222);
        core::ptr::write_volatile((v_sub + 4096) as *mut u64, 0xABCD_EF01_2345_6789);
    }

    let ep_master = unsafe { syscall4(SYS_EP_CREATE, 0, 0, 0, 0) };
    if errno::is_err(ep_master) {
        fail(b"sec4 ep_create failed");
    }
    let ep_srv = unsafe { syscall4(SYS_CAP_MINT, ep_master, 0, (CAP_READ | CAP_GRANT) as u64, 0) };
    let ep_cli = unsafe { syscall4(SYS_CAP_MINT, ep_master, 0, (CAP_WRITE | CAP_GRANT) as u64, 0x4242_CAFE) };
    let ep_cli2 = unsafe { syscall4(SYS_CAP_MINT, ep_cli, 0, CAP_WRITE as u64, 0x9999) };
    let esc = unsafe { syscall4(SYS_CAP_MINT, ep_cli2, 0, (CAP_READ | CAP_WRITE) as u64, 1) };
    if errno::is_err(ep_srv)
        || errno::is_err(ep_cli)
        || errno::is_err(ep_cli2)
        || esc != errno::err(EACCES)
    {
        fail(b"sec4 cap_mint failed");
    }
    if unsafe { syscall4(SYS_CAP_CLOSE, ep_master, 0, 0, 0) } != 0
        || unsafe { syscall4(SYS_CAP_CLOSE, ep_cli, 0, 0, 0) } != 0
    {
        fail(b"sec4 cap_close master/cli failed");
    }

    let worker_pid = unsafe { syscall4(SYS_THREAD_CREATE, 0, 12, 0, 0) };
    if errno::is_err(worker_pid) {
        fail(b"sec4 thread_create failed");
    }
    let ep_srv_w = unsafe { syscall4(SYS_CAP_MINT, ep_srv, worker_pid, CAP_READ as u64, 0) };
    if errno::is_err(ep_srv_w) || unsafe { syscall4(SYS_CAP_CLOSE, ep_srv, 0, 0, 0) } != 0 {
        fail(b"sec4 mint/close ep_srv failed");
    }

    let wstack = unsafe { syscall4(SYS_MMAP, 0, 8192, PROT_READ | PROT_WRITE, 0) };
    if errno::is_err(wstack) {
        fail(b"sec4 worker stack mmap failed");
    }
    SEC4_EP_SRV_CAP.store(ep_srv_w, core::sync::atomic::Ordering::Release);
    SEC4_BDF_ARG.store(bdf_arg, core::sync::atomic::Ordering::Release);
    if unsafe {
        syscall4(
            SYS_THREAD_START,
            worker_pid,
            sec4_ipc_worker as *const () as u64,
            wstack + 8192 - 8,
            0,
        )
    } != 0
    {
        fail(b"sec4 worker thread_start failed");
    }

    let mut req_data = [0u8; 32];
    req_data[..4].copy_from_slice(&0x1357_2468u32.to_le_bytes());
    let mut rep_data = [0u8; 64];
    let mut call_req = UserIpcMsg::zeroed();
    call_req.data_ptr = req_data.as_ptr() as u64;
    call_req.data_len = 32;
    call_req.caps[0] = shm_cap;
    call_req.cap_count = 1;
    let mut call_rep = UserIpcMsg::zeroed();
    call_rep.data_ptr = rep_data.as_mut_ptr() as u64;
    call_rep.data_cap = rep_data.len() as u32;

    if unsafe {
        syscall6(
            SYS_IPC_OP,
            IPC_OP_CALL,
            ep_cli2,
            &call_req as *const UserIpcMsg as u64,
            &mut call_rep as *mut UserIpcMsg as u64,
            0,
            0,
        )
    } != 0
    {
        fail(b"sec4 ipc CALL failed");
    }
    if call_rep.data_len != 16
        || &rep_data[..4] != &req_data[..4]
        || u32::from_le_bytes([rep_data[4], rep_data[5], rep_data[6], rep_data[7]]) != 0x5245_504C
    {
        fail(b"sec4 ipc CALL reply mismatch");
    }
    let w_exit = unsafe { syscall4(SYS_WAITPID, worker_pid, 0, 0, 0) };
    if (w_exit >> 8) != 55 {
        fail(b"sec4 ipc worker exit code mismatch");
    }
    if SEC4_UNAUTH_PCI.load(core::sync::atomic::Ordering::Acquire) != errno::err(EACCES)
        || SEC4_SHM_READ.load(core::sync::atomic::Ordering::Acquire) != 0xABCD_EF01_2345_6789
        || SEC4_PRIO_DURING.load(core::sync::atomic::Ordering::Acquire) > 8
        || SEC4_PRIO_AFTER.load(core::sync::atomic::Ordering::Acquire) != 12
    {
        fail(b"sec4 PI, SHM subrange, or PCI auth check failed");
    }

    let send_closed = unsafe {
        syscall6(
            SYS_IPC_OP,
            IPC_OP_SEND,
            ep_cli2,
            &call_req as *const UserIpcMsg as u64,
            0,
            0,
            0,
        )
    };
    if send_closed != errno::err(EPIPE) {
        fail(b"sec4 closed endpoint did not return EPIPE");
    }
    if unsafe { syscall4(SYS_CAP_CLOSE, ep_cli2, 0, 0, 0) } != 0
        || unsafe { syscall4(SYS_SHM_UNMAP, shm_cap, 0, 0, 0) } != 0
        || unsafe { syscall4(SYS_CAP_CLOSE, shm_cap, 0, 0, 0) } != 0
        || unsafe { syscall4(SYS_MUNMAP, wstack, 8192, 0, 0) } != 0
    {
        fail(b"sec4 endpoint/shm/stack cleanup failed");
    }

    // 4c. Multi-source Waitset: Timeout + Endpoint + ProcessExit + Signal
    let ws_empty = unsafe { syscall4(SYS_WAITSET_CREATE, 0, 0, 0, 0) };
    if errno::is_err(ws_empty) {
        fail(b"sec4 waitset_create empty failed");
    }
    let mut ev_buf = [UserWaitEvent::zeroed(); 4];
    let ws_to = unsafe {
        syscall4(SYS_WAITSET_WAIT, ws_empty, ev_buf.as_mut_ptr() as u64, 4, 2_000_000)
    };
    if ws_to != errno::err(ETIMEDOUT) {
        fail(b"sec4 waitset timeout mismatch");
    }

    let ws = unsafe { syscall4(SYS_WAITSET_CREATE, 0, 0, 0, 0) };
    let ep_w = unsafe { syscall4(SYS_EP_CREATE, 0, 0, 0, 0) };
    let child_pid = sys_spawn(exit_elf).unwrap_or_else(|_| fail(b"sec4 waitset child spawn failed"));
    if errno::is_err(ws)
        || errno::is_err(ep_w)
        || unsafe { syscall6(SYS_WAITSET_CTL, ws, WAITSET_CTL_ADD, WAIT_KIND_ENDPOINT, ep_w, 0x111, 0) } != 0
        || unsafe { syscall6(SYS_WAITSET_CTL, ws, WAITSET_CTL_ADD, WAIT_KIND_PROCESS, child_pid, 0x222, 0) } != 0
        || unsafe { syscall6(SYS_WAITSET_CTL, ws, WAITSET_CTL_ADD, WAIT_KIND_SIGNAL, 0x80, 0x333, 0) } != 0
    {
        fail(b"sec4 waitset_ctl add failed");
    }

    let mut ws_msg = UserIpcMsg::zeroed();
    ws_msg.data_ptr = req_data.as_ptr() as u64;
    ws_msg.data_len = 4;
    if unsafe {
        syscall6(SYS_IPC_OP, IPC_OP_SEND, ep_w, &ws_msg as *const UserIpcMsg as u64, 0, 0, 0)
    } != 0
        || unsafe { syscall4(SYS_SIGNAL, 1, 0x80, 0, 0) } != 0
    {
        fail(b"sec4 waitset trigger send/signal failed");
    }

    let mut seen_ep = false;
    let mut seen_proc = false;
    let mut seen_sig = false;
    for _ in 0..8 {
        if seen_ep && seen_proc && seen_sig {
            break;
        }
        let n = unsafe {
            syscall4(SYS_WAITSET_WAIT, ws, ev_buf.as_mut_ptr() as u64, 4, 500_000_000)
        };
        if errno::is_err(n) {
            fail(b"sec4 waitset batch wait failed");
        }
        for i in 0..(n as usize) {
            let ev = ev_buf[i];
            if ev.key == 0x111 && (ev.events & EVT_READABLE) != 0 {
                seen_ep = true;
            } else if ev.key == 0x222 && (ev.events & EVT_PROC_EXIT) != 0 {
                seen_proc = true;
            } else if ev.key == 0x333 && (ev.events & EVT_SIGNAL) != 0 {
                seen_sig = true;
            }
        }
    }
    if !seen_ep || !seen_proc || !seen_sig {
        fail(b"sec4 waitset missed one of endpoint/process/signal events");
    }
    let _ = unsafe { syscall6(SYS_WAITSET_CTL, ws, WAITSET_CTL_DEL, WAIT_KIND_ENDPOINT, ep_w, 0, 0) };
    let _ = unsafe { syscall4(SYS_WAITPID, child_pid, 0, 0, 0) };
    let _ = unsafe { syscall4(SYS_CAP_CLOSE, ep_w, 0, 0, 0) };

    // 4d. SYS_PCI_CFG_CTRL Bus Master + 128-page (512KB) DMA ceiling (>64 pages)
    if unsafe { syscall4(SYS_PCI_CFG_CTRL, bdf_arg, PCI_CTRL_ENABLE_BUS_MASTER, 0, 0) } != 0 {
        fail(b"sec4 PCI_CFG_CTRL bus master failed");
    }
    let cmd_after = unsafe { syscall4(SYS_PCI_CONFIG_READ, packed_bdf | 0x04, 0, 0, 0) };
    if (cmd_after & 0x0004) == 0 {
        fail(b"sec4 PCI bus master bit not set");
    }

    let mut big_dma_phys: u64 = 0;
    let big_dma_v = unsafe {
        syscall4(SYS_DMA_ALLOC, 128, &mut big_dma_phys as *mut u64 as u64, 0, 0)
    };
    if big_dma_v == u64::MAX || big_dma_phys == 0 {
        fail(b"sec4 128-page DMA alloc failed");
    }
    if unsafe { syscall4(SYS_DMA_FREE, big_dma_v, 128, 0, 0) } != 0 {
        fail(b"sec4 128-page DMA free failed");
    }

    sys_write(b"[abi_init] Sec4: 128GB/mprotect/EP+PI+SHM/Waitset/PCI/DMA512K=OK\n");
    sys_write(b"[abi_init] ABI self-test OK\n");
    loop {
        sys_yield();
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    fail(b"panic in abi_init");
}
