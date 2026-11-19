// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # أرقام Syscall — المصدر الوحيد للحقيقة
///
/// يُشارَك بين kernel/ipc/mod.rs وأي ملف يحتاج أرقام Syscall.
/// يُستورَد من user-space عبر نسخته في libqet4 أيضاً.

pub const SYS_EXIT:         u64 = 0;
pub const SYS_WRITE:        u64 = 1;
pub const SYS_SEND:         u64 = 2;
pub const SYS_RECV:         u64 = 3;
pub const SYS_YIELD:        u64 = 4;
pub const SYS_SPAWN:        u64 = 5;
pub const SYS_GET_SENDER:   u64 = 6;
pub const SYS_DRAW:         u64 = 7;   // VGA text (backward compat)
pub const SYS_READ_KEY:     u64 = 8;
pub const SYS_GET_FB_INFO:  u64 = 9;   // جلب معلومات الـ Framebuffer
pub const SYS_DRAW_FB:      u64 = 10;  // blit بيكسلات من userspace إلى FB
pub const SYS_DRAW_CHAR_FB: u64 = 11;  // رسم حرف عبر خط الكرنل
pub const SYS_FILL_FB_RECT: u64 = 12;  // تعبئة مستطيل بلون صلب (compositor)
pub const SYS_RECV2:        u64 = 13;  // استقبال رسالة مع reply_port
pub const SYS_SIGNAL:       u64 = 14;  // ⑦ إرسال إشعار بتات لعملية (non-blocking O(1))
pub const SYS_WAIT_SIGNAL:  u64 = 15;  // ⑦ انتظار إشعار بتات (ينام لو لا بتات مطابقة)
pub const SYS_IRQ_LISTEN:   u64 = 16;  // ⑧ تسجيل عملية لاستقبال IRQ n عبر signal_bit
pub const SYS_IRQ_ACK:      u64 = 17;  // ⑧ unmask IRQ بعد انتهاء driver من القراءة
pub const SYS_PORT_IO:      u64 = 18;  // ⑧ I/O port read/write (قائمة بيضاء فقط)
pub const SYS_DEV_MAP:      u64 = 19;  // ⑧ ربط MMIO بفضاء العملية (uncacheable)
pub const SYS_SHM_CREATE:   u64 = 20;  // ⑨ حجز إطارات فيزيائية → handle
pub const SYS_SHM_MAP:      u64 = 21;  // ⑨ ربط SHM بفضاء المستدعي
pub const SYS_SHM_GRANT:    u64 = 22;  // ⑨ ربط SHM بفضاء عملية أخرى (Zero-Copy)
pub const SYS_SHM_UNMAP:    u64 = 23;  // ⑨ فك ربط + ref_count
pub const SYS_SET_PRIORITY: u64 = 24;  // ⑪ ضبط أولوية العملية الحالية (0-15)
pub const SYS_GET_PRIORITY: u64 = 25;  // ⑪ قراءة أولوية العملية الحالية
pub const SYS_MMAP:         u64 = 26;  // ⑮ حجز ذاكرة ديناميكية
pub const SYS_MUNMAP:       u64 = 27;  // ⑮ تحرير ذاكرة ديناميكية
pub const SYS_DMA_ALLOC:    u64 = 28;  // ⑰ حجز ذاكرة DMA متصلة (NVMe/درايفرات)
pub const SYS_PORT_CONNECT: u64 = 29;  // ⑱ ربط منفذ جديد لـ target slot (Name Server)
pub const SYS_REBOOT:       u64 = 30;  // Phase 37-D: إعادة تشغيل الجهاز (PID 1 فقط)
pub const SYS_SHUTDOWN:     u64 = 31;  // Phase 37-D: إطفاء الجهاز عبر ACPI S5 (PID 1 فقط)
pub const SYS_WAITPID: u64 = 32;  // Phase 38-C: انتظار خروج عملية ابن
// P55-fix: تفويض وإلغاء الصلاحيات ديناميكياً (Capability Delegation)
pub const SYS_CAP_GRANT:  u64 = 33; // منح صلاحية مشتقة لعملية أخرى
pub const SYS_CAP_REVOKE: u64 = 34; // إلغاء صلاحية مُفوَّضة مسبقاً
// P86-fix: نداء رد مخصص يتجاوز MAX_PORTS — يستقبل reply_token (slot رقمي خام) من sys_recv2
pub const SYS_REPLY:      u64 = 35; // الرد المباشر على العميل بتوكن sys_recv2
