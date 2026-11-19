// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// core/src/services.rs — إطلاق خدمات userspace
//
// نسخة Phase 33 من نقطة الربط العليا النظيفة.
// تُشير للمسارات الصحيحة لمجلد الخدمات في tamra/.
//
// ⚠️ يجب بناء services/ --release أولاً (build.sh يضمن الترتيب)

use crate::hal::{TextOutput, Color};
use crate::arch::EarlyConsole;

// ── InitRD: بيانات الخدمات مدمجة في النواة ───────────────────────────────────
// المسارات من منظور core/src/ → ../../.. = جذر qet4 → ../tamra = مجلد tamra

static INIT_ELF: &[u8] = include_bytes!(
    "../../../tamra/services/init/target/x86_64-qet4-user/release/init"
);

static VFS_ELF: &[u8] = include_bytes!(
    "../../../tamra/services/vfs_server/target/x86_64-qet4-user/release/vfs_server"
);

static DISP_ELF: &[u8] = include_bytes!(
    "../../../tamra/services/display_server/target/x86_64-qet4-user/release/display_server"
);

#[cfg(not(feature = "abi-test-input"))]
static INPUT_ELF: &[u8] = include_bytes!(
    "../../../tamra/services/input_server/target/x86_64-qet4-user/release/input_server"
);

#[cfg(feature = "abi-test-input")]
static INPUT_ELF: &[u8] = include_bytes!(
    "../../../tamra/services/input_server/target_abi/x86_64-qet4-user/release/input_server"
);

#[cfg(feature = "abi-test-input")]
static SPIN_ELF: &[u8] = include_bytes!(
    "../../tests/spin/target/x86_64-qet4-user/release/spin"
);

static DEMO_ELF: &[u8] = include_bytes!(
    "../../../tamra/services/demo_app/target/x86_64-qet4-user/release/demo_app"
);

static NS_ELF: &[u8] = include_bytes!(
    "../../../tamra/services/name_server/target/x86_64-qet4-user/release/name_server"
);

static NVME_ELF: &[u8] = include_bytes!(
    "../../../tamra/services/nvme_driver/target/x86_64-qet4-user/release/nvme_driver"
);

/// إطلاق كل الخدمات وربط منافذ IPC.
/// ⚠️ يُستدعى والمقاطعات **معطّلة** — irq_enable يتم بعد العودة.
pub fn spawn_all_services(out: &mut EarlyConsole) {
    use crate::{sched, ipc};

    // ── Phase 1: init ─────────────────────────────────────────────────────────
    out.write_colored("\nSpawning init (PID 1)...\n", Color::LightCyan, Color::Black);
    let init_pid = match unsafe { sched::spawn_from_elf(INIT_ELF) } {
        Ok(pid) => {
            out.write_colored("[core] init spawned — PID: ", Color::LightGreen, Color::Black);
            write_u64(out, pid);
            out.write_str("\n");
            if let Some(init_slot) = unsafe { sched::find_task_slot(pid) } {
                unsafe {
                    sched::kernel_grant_cap(
                        init_slot,
                        crate::cap::Capability::new(
                            crate::cap::CapType::Spawn,
                            0,
                            crate::cap::CAP_WRITE,
                        ),
                    );
                    // منح CapType::Endpoint لـ init (إصلاح P12)
                    // init هو المنسق الوحيد الذي يربط الخدمات ببعضها عبر sys_port_connect
                    sched::kernel_grant_cap(
                        init_slot,
                        crate::cap::Capability::new(
                            crate::cap::CapType::Endpoint,
                            0,
                            crate::cap::CAP_WRITE,
                        ),
                    );
                    // منح CapType::Io لـ init (إصلاح P23)
                    // init تحتاج sys_write للطباعة التشخيصية خلال الإقلاع
                    sched::kernel_grant_cap(
                        init_slot,
                        crate::cap::Capability::new(
                            crate::cap::CapType::Io,
                            0,
                            crate::cap::CAP_READ | crate::cap::CAP_WRITE,
                        ),
                    );
                }
            }
            pid
        }
        Err(reason) => {
            out.write_colored("FATAL: Failed to load init.elf\n", Color::LightRed, Color::Black);
            out.write_str(reason);
            panic!("init.elf load failed — system halted");
        }
    };

    // ── Phase 1.5: name_server ────────────────────────────────────────────────
    out.write_colored("Spawning name_server...\n", Color::LightCyan, Color::Black);
    match unsafe { sched::spawn_from_elf(NS_ELF) } {
        Ok(ns_pid) => {
            out.write_colored("[core] name_server spawned — PID: ", Color::LightGreen, Color::Black);
            write_u64(out, ns_pid);
            out.write_str("\n");
            if let Some(ns_slot) = unsafe { sched::find_task_slot(ns_pid) } {
                sched::set_name_server_slot(ns_slot);
                if let Some(init_slot) = unsafe { sched::find_task_slot(init_pid) } {
                    if unsafe { sched::kernel_grant_port_pair(init_slot, ns_slot) }.is_err() { crate::serial_log!("[services] WARN: kernel_grant_port_pair failed — no free IPC ports"); }
                    out.write_colored("[core] IPC linked: init <-> ns\n",
                                      Color::LightGreen, Color::Black);
                }
                // منح CapType::Endpoint لـ name_server (إصلاح P12)
                // name_server هو الوسيط الذي يربط العمليات ببعضها — يحتاج Endpoint cap
                unsafe {
                    sched::kernel_grant_cap(
                        ns_slot,
                        crate::cap::Capability::new(
                            crate::cap::CapType::Endpoint,
                            0,
                            crate::cap::CAP_WRITE,
                        ),
                    );
                }
            }
        }
        Err(reason) => {
            out.write_colored("WARN: name_server failed: ", Color::Yellow, Color::Black);
            out.write_str(reason);
            out.write_str("\n");
        }
    }

    // ── Phase 2: vfs_server ───────────────────────────────────────────────────
    out.write_colored("Spawning vfs_server...\n", Color::LightCyan, Color::Black);
    match unsafe { sched::spawn_from_elf(VFS_ELF) } {
        Ok(vfs_pid) => {
            out.write_colored("[core] vfs_server spawned — PID: ", Color::LightGreen, Color::Black);
            write_u64(out, vfs_pid);
            out.write_str("\n");
            if let (Some(init_slot), Some(vfs_slot)) = unsafe {(
                sched::find_task_slot(init_pid),
                sched::find_task_slot(vfs_pid),
            )} {
                if unsafe { sched::kernel_grant_port_pair(init_slot, vfs_slot) }.is_err() { crate::serial_log!("[services] WARN: kernel_grant_port_pair failed — no free IPC ports"); }
            }
        }
        Err(reason) => {
            out.write_colored("WARN: vfs_server failed: ", Color::Yellow, Color::Black);
            out.write_str(reason);
            out.write_str("\n");
        }
    }

    // ── Phase 3: display_server ───────────────────────────────────────────────
    out.write_colored("Spawning display_server...\n", Color::LightCyan, Color::Black);
    let saved_disp_pid = match unsafe { sched::spawn_from_elf(DISP_ELF) } {
        Ok(disp_pid) => {
            out.write_colored("[core] display_server spawned — PID: ", Color::LightGreen, Color::Black);
            write_u64(out, disp_pid);
            out.write_str("\n");
            if let (Some(init_slot), Some(disp_slot)) = unsafe {(
                sched::find_task_slot(init_pid),
                sched::find_task_slot(disp_pid),
            )} {
                if unsafe { sched::kernel_grant_port_pair(init_slot, disp_slot) }.is_err() { crate::serial_log!("[services] WARN: kernel_grant_port_pair failed — no free IPC ports"); }
                // منح CapType::DeviceMap + Io لـ display_server (إصلاح P23)
                // DeviceMap: للوصول لـ framebuffer عبر sys_draw_fb
                // Io: للطباعة التشخيصية عبر sys_write
                unsafe {
                    sched::kernel_grant_cap(
                        disp_slot,
                        crate::cap::Capability::new(
                            crate::cap::CapType::DeviceMap,
                            u64::MAX, // P155-fix: Wildcard — matches any phys_base
                            crate::cap::CAP_WRITE,
                        ),
                    );
                    sched::kernel_grant_cap(
                        disp_slot,
                        crate::cap::Capability::new(
                            crate::cap::CapType::Io,
                            0,
                            crate::cap::CAP_READ | crate::cap::CAP_WRITE,
                        ),
                    );
                }
            }
            disp_pid
        }
        Err(reason) => {
            out.write_colored("WARN: display_server failed: ", Color::Yellow, Color::Black);
            out.write_str(reason);
            out.write_str("\n");
            0u64
        }
    };

    // ── Phase 4: input_server ─────────────────────────────────────────────────
    out.write_colored("Spawning input_server...\n", Color::LightCyan, Color::Black);
    match unsafe { sched::spawn_from_elf(INPUT_ELF) } {
        Ok(input_pid) => {
            out.write_colored("[core] input_server spawned — PID: ", Color::LightGreen, Color::Black);
            write_u64(out, input_pid);
            out.write_str("\n");

            ipc::INPUT_SERVER_PID.store(input_pid, core::sync::atomic::Ordering::Release);

            if let (Some(init_slot), Some(input_slot)) = unsafe {(
                sched::find_task_slot(init_pid),
                sched::find_task_slot(input_pid),
            )} {
                if unsafe { sched::kernel_grant_port_pair(init_slot, input_slot) }.is_err() { crate::serial_log!("[services] WARN: kernel_grant_port_pair failed — no free IPC ports"); }
                // منح CapType::Io لـ input_server (إصلاح P13)
                // يحتاجها للوصول لـ 0x60 (PS/2 data) و 0x3F8 (Serial) عبر sys_port_io
                // P23: نفس الـ cap يُتيح sys_write للطباعة التشخيصية
                unsafe {
                    sched::kernel_grant_cap(
                        input_slot,
                        crate::cap::Capability::new(
                            crate::cap::CapType::Io,
                            0,
                            crate::cap::CAP_READ | crate::cap::CAP_WRITE,
                        ),
                    );
                }
                // P103-fix: منح CapType::Irq لـ input_server للاستماع لـ IRQ1 (Keyboard) و IRQ12 (Mouse)
                // بدون هذه الصلاحية: sys_irq_listen(1,..) و sys_irq_ack(1) يُرفضان دائماً
                // → input_server لا يستقبل أي مقاطعة عتادية → النظام لا يستجيب لأي مدخل
                unsafe {
                    // IRQ1 = PS/2 Keyboard
                    sched::kernel_grant_cap(
                        input_slot,
                        crate::cap::Capability::new(
                            crate::cap::CapType::Irq,
                            1, // target = irq_num = 1
                            crate::cap::CAP_READ | crate::cap::CAP_WRITE,
                        ),
                    );
                    // IRQ12 = PS/2 Mouse
                    sched::kernel_grant_cap(
                        input_slot,
                        crate::cap::Capability::new(
                            crate::cap::CapType::Irq,
                            12, // target = irq_num = 12
                            crate::cap::CAP_READ | crate::cap::CAP_WRITE,
                        ),
                    );
                }
            }

            #[cfg(feature = "abi-test-input")]
            match unsafe { sched::spawn_from_elf(SPIN_ELF) } {
                Ok(spin_pid) => {
                    out.write_colored("[core] spin spawned — PID: ", Color::LightGreen, Color::Black);
                    write_u64(out, spin_pid);
                    out.write_str("\n");
                }
                Err(r) => {
                    out.write_colored("WARN: spin failed: ", Color::Yellow, Color::Black);
                    out.write_str(r);
                    out.write_str("\n");
                }
            }
        }
        Err(reason) => {
            out.write_colored("WARN: input_server failed: ", Color::Yellow, Color::Black);
            out.write_str(reason);
            out.write_str("\n");
        }
    }

    // ── Phase 5: demo_app ─────────────────────────────────────────────────────
    out.write_colored("Spawning demo_app...\n", Color::LightCyan, Color::Black);
    match unsafe { sched::spawn_from_elf(DEMO_ELF) } {
        Ok(demo_pid) => {
            out.write_colored("[core] demo_app spawned — PID: ", Color::LightGreen, Color::Black);
            write_u64(out, demo_pid);
            out.write_str("\n");
            if let (Some(init_slot), Some(demo_slot)) = unsafe {(
                sched::find_task_slot(init_pid),
                sched::find_task_slot(demo_pid),
            )} {
                if unsafe { sched::kernel_grant_port_pair(init_slot, demo_slot) }.is_err() { crate::serial_log!("[services] WARN: kernel_grant_port_pair failed — no free IPC ports"); }
                if saved_disp_pid != 0 {
                    if let (Some(disp_slot), Some(demo_slot2)) = unsafe {(
                        sched::find_task_slot(saved_disp_pid),
                        sched::find_task_slot(demo_pid),
                    )} {
                        if unsafe { sched::kernel_grant_port_pair(demo_slot2, disp_slot) }.is_err() { crate::serial_log!("[services] WARN: kernel_grant_port_pair failed — no free IPC ports"); }
                    }
                }
                let _ = (init_slot, demo_slot);
            }
        }
        Err(reason) => {
            out.write_colored("WARN: demo_app failed: ", Color::Yellow, Color::Black);
            out.write_str(reason);
            out.write_str("\n");
        }
    }

    // ── Phase 6: nvme_driver ──────────────────────────────────────────────────
    out.write_colored("Spawning nvme_driver...\n", Color::LightCyan, Color::Black);
    match unsafe { sched::spawn_from_elf(NVME_ELF) } {
        Ok(nvme_pid) => {
            out.write_colored("[core] nvme_driver spawned — PID: ", Color::LightGreen, Color::Black);
            write_u64(out, nvme_pid);
            out.write_str("\n");
            // منح CapType::Io لـ nvme_driver (إصلاح P13)
            // يحتاجها للوصول لـ PCI Config Space (0xCF8/0xCFC) لاكتشاف NVMe controller
            // هذه الصلاحية تُمنح للدرايفر المتخصص حصراً وليس للجميع
            if let Some(nvme_slot) = unsafe { sched::find_task_slot(nvme_pid) } {
                unsafe {
                    sched::kernel_grant_cap(
                        nvme_slot,
                        crate::cap::Capability::new(
                            crate::cap::CapType::Io,
                            0,
                            crate::cap::CAP_READ | crate::cap::CAP_WRITE,
                        ),
                    );
                    // P103-fix: منح CapType::Irq لـ nvme_driver للاستماع لمقاطعات NVMe MSI (IRQ 32-39)
                    // NVMe يستخدم MSI/MSI-X في النطاق 32..47 (vectors 0x30..0x3F)
                    // بدون هذه الصلاحية: sys_irq_listen(32,..) يُرفض → الـ driver لا يستقبل أي نداء إكمال I/O
                    for irq in 32u64..40u64 {
                        sched::kernel_grant_cap(
                            nvme_slot,
                            crate::cap::Capability::new(
                                crate::cap::CapType::Irq,
                                irq, // target = irq_num
                                crate::cap::CAP_READ | crate::cap::CAP_WRITE,
                            ),
                        );
                    }
                    // P109-fix: منح CapType::DeviceMap لـ nvme_driver لتمكين:
                    //   - sys_dev_map: ربط BAR0 (NVMe MMIO registers) في فضاء العناوين
                    //   - sys_dma_alloc: تخصيص مناطق DMA للـ submission/completion queues
                    // بدون هذه الصلاحية: كلا syscall يُرفضان → الـ driver لا يعمل أبداً
                    sched::kernel_grant_cap(
                        nvme_slot,
                        crate::cap::Capability::new(
                            crate::cap::CapType::DeviceMap,
                            u64::MAX, // P155-fix: Wildcard — matches any phys_base
                            crate::cap::CAP_READ | crate::cap::CAP_WRITE,
                        ),
                    );
                }
            }
        }
        Err(reason) => {
            out.write_colored("WARN: nvme_driver failed: ", Color::Yellow, Color::Black);
            out.write_str(reason);
            out.write_str("\n");
        }
    }
}

fn write_u64(out: &mut impl TextOutput, mut n: u64) {
    if n == 0 { out.write_str("0"); return; }
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    while n > 0 && i > 0 { i -= 1; buf[i] = b'0' + (n % 10) as u8; n /= 10; }
    out.write_str(core::str::from_utf8(&buf[i..]).unwrap_or("?"));
}
