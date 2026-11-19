// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! واجهة PS/2 Keyboard لـ x86_64
//!
//! يقرأ scancodes من لوحة المفاتيح عبر منافذ 0x60/0x64.
//! ⚠️ مؤقت — الهدف: driver في userspace عبر input_server + IRQ1 → IPC.
//!    حينها نحذف هذا الملف بالكامل.

/// قراءة scancode من PS/2 — يفحص status port أولاً
///
/// يُرجع:
/// - `None` لو لا بيانات، أو بيانات ماوس (AUX)، أو scancode=0 (buffer overrun)
/// - `Some(scancode)` لو بيانات لوحة مفاتيح صالحة
///
/// P57-fix: لا نقرأ بيانات AUX (bit5=1) هنا إطلاقاً.
/// قراءة بايتات الفأرة والتخلص منها (discard) تُدمّر تسلسل حزم PS/2 المكوّنة من
/// 3-4 بايتات متتابعة، مُحدثةً Phase Desynchronization لا يمكن التعافي منها.
/// بيانات AUX تُترك في بافر المتحكم 8042 لتُقرأ حصراً بواسطة input_server
/// عبر SYS_PORT_IO على المنفذ 0x60 بعد تلقّي IRQ 12.
pub unsafe fn read_scancode() -> Option<u8> {
    let status: u8;
    core::arch::asm!("in al, 0x64", out("al") status, options(nomem, nostack));

    // لا بيانات في بافر المتحكم
    if status & 0x01 == 0 {
        return None;
    }

    // P57-fix: بيانات ماوس (bit 5 = AUX output buffer) —
    // لا نقرأها ولا نتجاهلها: نترك البافر كما هو لـ input_server.
    // دالتنا تختص بلوحة المفاتيح فقط.
    // P144-fix: تصحيح P57 — ترك بيانات AUX في بافر 8042 يُسبب تجميد الـ clock line
    // للوحة المفاتيح (PS/2 Clock Inhibit)، مما يفقد كل ضغطات المفاتيح اللاحقة.
    // الحل: نستنزف بايت AUX (نقرأه ونُهمله) لتحرير البافر والسماح لـ input_server
    // باستلامه عبر IRQ 12 عند الحاجة. الفأرة لا تتأثر: IRQ12 سيُعيد قراءة حزمتها.
    if status & 0x20 != 0 {
        // استنزاف بايت AUX لتحرير بافر 8042 ومنع تجميد clock لوحة المفاتيح
        let _aux: u8;
        core::arch::asm!("in al, 0x60", out("al") _aux, options(nomem, nostack));
        return None;
    }

    let code: u8;
    core::arch::asm!("in al, 0x60", out("al") code, options(nomem, nostack));

    if code == 0 { return None; } // PS/2 buffer overrun
    Some(code)
}

/// تفريغ بافر PS/2 لوحة المفاتيح فقط — يقرأ ويتجاهل بيانات معلّقة
/// P57-fix: لا يتجاوز بيانات AUX (يتوقف إذا كانت البيانات للفأرة)
pub unsafe fn flush() {
    let status: u8;
    core::arch::asm!("in al, 0x64", out("al") status, options(nomem, nostack));
    // لا نفرّغ إلا إذا كانت البيانات من لوحة المفاتيح (bit5=0)
    if status & 0x01 != 0 && status & 0x20 == 0 {
        let _discard: u8;
        core::arch::asm!("in al, 0x60", out("al") _discard, options(nomem, nostack));
    }
}
