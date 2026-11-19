// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! # Qet4 API — واجهة استدعاءات نظام نواة (العقد المقدس)
//!
//! هذه المكتبة هي **الواجهة الثابتة الوحيدة** بين النواة والعالم الخارجي.
//! كل برنامج مستخدم (سائق، خدمة، تطبيق) يعتمد فقط على هذه المكتبة.
//!
//! # القاعدة الذهبية
//! **أرقام الاستدعاءات وتوقيعاتها لا تتغير أبداً.**
//! النواة حرة في تغيير كل شيء داخلها (خوارزميات، هياكل بيانات)
//! طالما تحترم هذا العقد.
//!
//! # اتفاقية الاستدعاء (Syscall ABI)
//! ```text
//! rax = رقم الاستدعاء
//! rdi = المعامل الأول (arg1)
//! rsi = المعامل الثاني (arg2)
//! rdx = المعامل الثالث (arg3)
//! r10 = المعامل الرابع (arg4) — ليس rcx لأن syscall يكتب فيه!
//!
//! القيمة المرجعة في rax
//! ```

#![no_std]

// ══════════════════════════════════════════════════════════════
//  أرقام الاستدعاءات — ثابتة للأبد
// ══════════════════════════════════════════════════════════════

/// إنهاء العملية الحالية
pub const SYS_EXIT: u64 = 0;

/// كتابة نص على الشاشة
/// - arg1: مؤشر للنص
/// - arg2: طول النص
pub const SYS_WRITE: u64 = 1;

/// إرسال رسالة عبر منفذ IPC
/// - arg1: رقم المنفذ (port_index) — ليس PID!
/// - arg2: مؤشر للرسالة
/// - arg3: طول الرسالة
pub const SYS_SEND: u64 = 2;

/// استقبال رسالة (يحظر حتى وصول رسالة)
/// - arg1: مؤشر لمخزن الاستقبال
/// - arg2: حجم المخزن
/// - يرجع: طول الرسالة الفعلي
pub const SYS_RECV: u64 = 3;

/// التنازل عن المعالج طوعياً
pub const SYS_YIELD: u64 = 4;

/// إطلاق عملية مستخدم جديدة من بيانات ELF مدمجة
/// - arg1: مؤشر لبيانات ELF
/// - arg2: حجم البيانات
/// - يرجع: PID العملية الجديدة عند النجاح
/// ⚠️  يتطلب صلاحية PID 1 (init) — أي عملية أخرى تستقبل EPERM
/// ⚠️  TODO: استبدال بـ Capability Token حقيقي في مرحلة لاحقة
pub const SYS_SPAWN: u64 = 5;

/// جلب PID آخر مرسل استُقبلت منه رسالة عبر SYS_RECV
/// - لا معاملات
/// - يرجع: PID المرسل (0 = لم تُستقبل أي رسالة بعد)
pub const SYS_GET_SENDER: u64 = 6;

/// رسم حرف واحد على VGA بموضع وألوان محددة
/// - arg1=col (0..79), arg2=row (0..24)
/// - arg3=packed: bits[7:0]=ch, bits[15:8]=(bg<<4|fg)
/// ✅ 3 معاملات فقط — لا تغيير لـ ABI أو syscall_dispatch
pub const SYS_DRAW: u64 = 7;

/// قراءة scancode من لوحة المفاتيح PS/2 — non-blocking
/// الترميز:
///   0x01..=0xFF → Ok(Some(scancode))
///   0x100       → Ok(None)  (لا بيانات حالياً)
///   ≥ 1<<63      → Err(code) (EACCES, EFAULT, ...)
pub const SYS_READ_KEY: u64 = 8;

/// جلب معلومات Framebuffer إلى بنية FbInfo في userspace
/// - arg1: ptr لـ FbInfo ([u32; 4])
/// - يُعيد: pitch*height (بايتات) أو u64::MAX (لا FB)
pub const SYS_GET_FB_INFO: u64 = 9;

/// Blit بيكسلات من userspace إلى FB مباشرة
/// - arg1: src_ptr (user buffer)
/// - arg2: dst_offset (بايت offset في FB)
/// - arg3: len
pub const SYS_DRAW_FB: u64 = 10;

/// رسم حرف ASCII على FB عبر خط الكرنل (Terminus16)
/// - arg1: ch | (x << 16) | (y << 32)
/// - arg2: fg = R|(G<<8)|(B<<16)
/// - arg3: bg = R|(G<<8)|(B<<16)
pub const SYS_DRAW_CHAR_FB:  u64 = 11;
pub const SYS_FILL_FB_RECT:  u64 = 12;  // تعبئة مستطيل بلون صلب
pub const SYS_RECV2:         u64 = 13;  // 🆕 استقبال رسالة مع reply_port

/// SYS_ARG_ECHO — يتحقق من صحة arg translation (نسخة الاختبار فقط)
#[cfg(feature = "abi-selftest")]
pub const SYS_ARG_ECHO: u64 = 98;

/// SYS_GET_SWITCH_COUNT — عداد التبديلات عن yield (نسخة الاختبار فقط)
#[cfg(feature = "abi-selftest")]
pub const SYS_GET_SWITCH_COUNT: u64 = 99;

/// SYS_FREE_FRAMES — عدد الإطارات الحرة في PMM (نسخة الاختبار فقط)
/// يُستخدم في اختبار ضغط reap: spawn+exit 50 مرة → free_frames يعود لقيمته
#[cfg(feature = "abi-selftest")]
pub const SYS_FREE_FRAMES: u64 = 97;

// ══════════════════════════════════════════════════════════════
//  بنية معلومات الـ Framebuffer
// ══════════════════════════════════════════════════════════════

/// معلومات الـ Framebuffer المُعادة من الكرنل عبر SYS_GET_FB_INFO
#[repr(C)]
pub struct FbInfo {
    pub width:  u32,
    pub height: u32,
    pub pitch:  u32,
    /// مدمج: bytes_pp | (r_pos<<8) | (g_pos<<16) | (b_pos<<24)
    pub fmt:    u32,
    // Phase 36: العنوان الفيزيائي لـ sys_dev_map
    pub phys_lo: u32,  // 32 bit سفلي من phys_addr
    pub phys_hi: u32,  // 32 bit علوي من phys_addr
}

impl FbInfo {
    pub const fn zeroed() -> Self { FbInfo { width:0, height:0, pitch:0, fmt:0, phys_lo:0, phys_hi:0 } }
    pub fn bytes_pp(&self) -> u8  { (self.fmt & 0xFF) as u8 }
    pub fn r_pos(&self)   -> u8  { ((self.fmt >> 8)  & 0xFF) as u8 }
    pub fn g_pos(&self)   -> u8  { ((self.fmt >> 16) & 0xFF) as u8 }
    pub fn b_pos(&self)   -> u8  { ((self.fmt >> 24) & 0xFF) as u8 }
    /// بايت R (من r_pos)
    pub fn r_byte(&self) -> usize { (self.r_pos() / 8) as usize }
    /// بايت G
    pub fn g_byte(&self) -> usize { (self.g_pos() / 8) as usize }
    /// بايت B
    pub fn b_byte(&self) -> usize { (self.b_pos() / 8) as usize }
    /// العنوان الفيزيائي الكامل (Phase 36)
    pub fn phys_addr(&self) -> u64 {
        (self.phys_lo as u64) | ((self.phys_hi as u64) << 32)
    }
    pub fn total_bytes(&self) -> usize {
        self.pitch as usize * self.height as usize
    }
}

// ══════════════════════════════════════════════════════════════
//  دوال الاستدعاء الآمنة
// ══════════════════════════════════════════════════════════════

/// تنفيذ استدعاء نظام بدون معاملات
#[inline(always)]
pub fn syscall0(num: u64) -> u64 {
    let mut ret = num;
    unsafe {
        core::arch::asm!(
            "syscall",
            inlateout("rax") ret,
            out("rcx") _,   // syscall يحفظ RIP هنا
            out("r11") _,   // syscall يحفظ RFLAGS هنا
            // 🔴 الـ kernel يُفسد r8/r9/r10 عبر syscall_entry.asm:
            //    mov r8, r10  → r8 = user's r10 (= user RSP بعد sysret!)
            out("r8")  _,
            out("r9")  _,
            out("r10") _,
            options(nostack),
        );
    }
    ret
}

/// تنفيذ استدعاء نظام بمعامل واحد
#[inline(always)]
pub fn syscall1(num: u64, arg1: u64) -> u64 {
    let mut ret = num;
    unsafe {
        core::arch::asm!(
            "syscall",
            inlateout("rax") ret,
            inlateout("rdi") arg1 => _,
            out("rcx") _,
            out("r11") _,
            // 🔴 kernel يُفسد r8 عبر: mov r8, r10 (r10 = user RSP بعد sysret)
            out("r8")  _,
            out("r9")  _,
            out("r10") _,
            options(nostack),
        );
    }
    ret
}

/// تنفيذ استدعاء نظام بمعاملين
#[inline(always)]
pub fn syscall2(num: u64, arg1: u64, arg2: u64) -> u64 {
    let mut ret = num;
    unsafe {
        core::arch::asm!(
            "syscall",
            inlateout("rax") ret,
            inlateout("rdi") arg1 => _,
            inlateout("rsi") arg2 => _,
            out("rcx") _,
            out("r11") _,
            // 🔴 kernel يُفسد r8 عبر: mov r8, r10 (r10 = user RSP بعد sysret)
            out("r8")  _,
            out("r9")  _,
            out("r10") _,
            options(nostack),
        );
    }
    ret
}

/// تنفيذ استدعاء نظام بثلاثة معاملات
#[inline(always)]
pub fn syscall3(num: u64, arg1: u64, arg2: u64, arg3: u64) -> u64 {
    let mut ret = num;
    unsafe {
        core::arch::asm!(
            "syscall",
            inlateout("rax") ret,
            inlateout("rdi") arg1 => _,
            inlateout("rsi") arg2 => _,
            inlateout("rdx") arg3 => _,
            out("rcx") _,
            out("r11") _,
            // 🔴 kernel يُفسد r8 عبر: mov r8, r10 (r10 = user RSP بعد sysret)
            out("r8")  _,
            out("r9")  _,
            out("r10") _,
            options(nostack),
        );
    }
    ret
}

// ══════════════════════════════════════════════════════════════
//  واجهة عالية المستوى — يستخدمها المبرمج العادي
// ══════════════════════════════════════════════════════════════

/// إنهاء العملية
pub fn exit() -> ! {
    syscall0(SYS_EXIT);
    // لن نصل هنا أبداً — النواة تقتل العملية
    loop {}
}

/// كتابة نص على الشاشة
pub fn write(msg: &[u8]) -> u64 {
    syscall2(SYS_WRITE, msg.as_ptr() as u64, msg.len() as u64)
}

/// كتابة سلسلة نصية على الشاشة
pub fn print(s: &str) -> u64 {
    write(s.as_bytes())
}

/// إرسال رسالة عبر منفذ IPC
pub fn send(port: usize, msg: &[u8]) -> u64 {
    syscall3(SYS_SEND, port as u64, msg.as_ptr() as u64, msg.len() as u64)
}

/// استقبال رسالة (يحظر حتى الوصول)
///
/// يُعيد عدد بايتات الرسالة المستلمة، أو `Err(())` عند فشل/timeout.
/// ملاحظة: ret==0 يُعامَل كخطأ — البروتوكول يستخدم رسائل بحجم ثابت
/// فصفر بايت لا تعني رسالة فارغة صالحة بل تعني لا توجد رسالة بعد.
pub fn recv(buf: &mut [u8]) -> Result<usize, ()> {
    let ret = syscall2(SYS_RECV, buf.as_mut_ptr() as u64, buf.len() as u64);
    if ret == u64::MAX || ret == 0 { Err(()) } else { Ok(ret as usize) }
}

/// نتيجة استقبال رسالة IPC عبر SYS_RECV2
pub struct RecvResult {
    /// طول الرسالة المنسوخ فعلاً (قد يكون أقل من طول الرسالة الأصلية لو الـ buffer أصغر)
    pub len: usize,
    /// رقم منفذ الرد — None لو المرسل ميت أو لا يوجد منفذ مطابق
    pub reply_port: Option<usize>,
}

/// استقبال رسالة مع معلومات الرد (SYS_RECV2)
///
/// مثل recv() لكن يرجع أيضاً رقم منفذ الرد مباشرة.
/// يُغني عن SYS_GET_SENDER + حساب المنفذ يدوياً (خدعة sender_pid - 2).
///
/// # القيمة المرجعة
/// `rax = (reply_port << 32) | copy_len`
/// - reply_port = 0xFFFFFFFF → None (المرسل ميت أو لا منفذ)
pub fn recv2(buf: &mut [u8]) -> Result<RecvResult, ()> {
    let ret = syscall2(SYS_RECV2, buf.as_mut_ptr() as u64, buf.len() as u64);
    if ret == u64::MAX { return Err(()); }

    let len = (ret & 0xFFFF_FFFF) as usize;
    let reply_raw = (ret >> 32) as u32;
    let reply_port = if reply_raw == 0xFFFF_FFFF {
        None
    } else {
        Some(reply_raw as usize)
    };

    if len == 0 { return Err(()); }
    Ok(RecvResult { len, reply_port })
}

/// إرسال رسالة عبر منفذ IPC مع فحص الأخطاء
///
/// الأخطاء:
/// - `u64::MAX`:   المنفذ غير صالح أو خطأ عام
/// - `u64::MAX-1`: لا صلاحية (المنفذ غير مُفعّل)
/// - `u64::MAX-2`: صندوق البريد ممتلئ (الرسالة لم تُرسل!)
pub fn try_send(port: usize, msg: &[u8]) -> Result<(), u64> {
    let ret = send(port, msg);
    if ret == 0 { Ok(()) } else { Err(ret) }
}

/// التنازل عن المعالج
pub fn yield_now() -> u64 {
    syscall0(SYS_YIELD)
}

/// إطلاق عملية مستخدم جديدة من بيانات ELF مدمجة
///
/// ⚠️  يتطلب صلاحية PID 1 (init) — EPERM لأي عملية أخرى
/// ⚠️  TODO: استبدال بـ Capability Token حقيقي في مرحلة لاحقة
///
/// - arg4 = r10 = عنوان `port_out` → الـ kernel يكتب فيه رقم المنفذ
/// - النجاح: Ok((pid, port))
/// - الفشل:  Err(errno): MAX=عام، MAX-1=EFAULT، MAX-2=EPERM
pub fn spawn(elf_data: &[u8]) -> Result<(u64, usize), u64> {
    let mut port_out: u64 = u64::MAX; // sentinel: لم يكتب الـ kernel بعد
    let mut ret = SYS_SPAWN;          // inlateout: يدخل SYS_SPAWN، يطلع pid
    unsafe {
        core::arch::asm!(
            "syscall",
            inlateout("rax") ret,                              // ✅ لا تعارض
            in("rdi")        elf_data.as_ptr() as u64,
            in("rsi")        elf_data.len() as u64,
            in("r10")        &mut port_out as *mut u64 as u64, // arg4 = out-pointer
            out("rcx")       _,
            out("r11")       _,
            options(nostack),
        );
    }
    // u64::MAX = خطأ عام، MAX-1 = EFAULT (مؤشر فاسد)، MAX-2 = EPERM
    if ret == u64::MAX || ret == u64::MAX - 1 || ret == u64::MAX - 2 {
        return Err(ret);
    }
    // لو بقي port_out على sentinel: الكرنل ما كتب فيه (فشل داخلي)
    if port_out == u64::MAX {
        return Err(u64::MAX);
    }
    Ok((ret, port_out as usize))
}

/// جلب PID آخر مرسل استُقبلت منه رسالة عبر SYS_RECV
/// - يُعيد 0 إذا لم تُستقبل أي رسالة بعد
pub fn get_sender() -> u64 {
    syscall0(SYS_GET_SENDER)
}

/// تحويل u64 لسلسلة بايتات عشرية في مخزن مُعطى — بدون heap
///
/// يُعيد شريحة من `buf` تحتوي التمثيل العشري للرقم.
/// مثال: `u64_to_str(42, &mut buf)` → `b"42"`
pub fn u64_to_str<'a>(mut n: u64, buf: &'a mut [u8; 20]) -> &'a [u8] {
    if n == 0 {
        buf[0] = b'0';
        return &buf[..1];
    }
    let mut i = buf.len();
    while n > 0 && i > 0 {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    &buf[i..]
}

/// رسم حرف واحد على VGA عند موضع محدد
///
/// - `col`: عمود 0..79، `row`: صف 0..24
/// - `ch`: حرف ASCII
/// - `fg`: لون النص (0..15)، `bg`: لون الخلفية (0..15)
/// - كلا اللونين مُقَيَّدان بـ 4 بت داخلياً
pub fn draw(col: usize, row: usize, ch: u8, fg: u8, bg: u8) -> u64 {
    let attr   = ((bg & 0x0F) << 4) | (fg & 0x0F);
    let packed = ((attr as u64) << 8) | (ch as u64);
    syscall3(SYS_DRAW, col as u64, row as u64, packed)
}

/// جلب معلومات الـ Framebuffer من الكرنل
/// يملأ `out` بالقيم الصحيحة ويُعيد true عند النجاح
pub fn get_fb_info(out: &mut FbInfo) -> bool {
    let ret = syscall1(SYS_GET_FB_INFO, out as *mut FbInfo as u64);
    ret != u64::MAX
}

/// Blit raw pixel bytes من userspace إلى الـ Framebuffer
/// src: شريحة من البيانات، dst_offset: byte offset في FB
/// يُعيد 0 عند النجاح، u64::MAX-N عند الخطأ
pub fn draw_fb(src: &[u8], dst_offset: usize) -> u64 {
    syscall3(SYS_DRAW_FB,
        src.as_ptr() as u64,
        dst_offset as u64,
        src.len() as u64)
}

/// رسم حرف ASCII واحد على الـ Framebuffer عبر خط الكرنل
/// fg/bg = (R, G, B)
pub fn draw_char_fb(ch: u8, x: usize, y: usize, fg: (u8,u8,u8), bg: (u8,u8,u8)) -> u64 {
    let a1 = (ch as u64)
           | ((x as u64) << 16)
           | ((y as u64) << 32);
    let a2 = (fg.0 as u64) | ((fg.1 as u64) << 8) | ((fg.2 as u64) << 16);
    let a3 = (bg.0 as u64) | ((bg.1 as u64) << 8) | ((bg.2 as u64) << 16);
    syscall3(SYS_DRAW_CHAR_FB, a1, a2, a3)
}

/// رسم سلسلة نصية على الـ Framebuffer سطراً سطراً
/// يعود بعدد الأحرف المرسومة
pub fn draw_str_fb(s: &str, x: usize, y: usize, fg: (u8,u8,u8), bg: (u8,u8,u8)) -> usize {
    const CHAR_W: usize = 8;
    let mut cx = x;
    let mut count = 0usize;
    for b in s.bytes() {
        draw_char_fb(b, cx, y, fg, bg);
        cx += CHAR_W;
        count += 1;
    }
    count
}

/// ملء صف واحد من الـ Framebuffer بلون ثابت (بدون heap)
/// row_buf: مخزن مؤقت بحجم pitch على الأقل
/// col = (R, G, B)
pub fn fill_fb_row(
    fb: &FbInfo,
    row: usize,
    color: (u8, u8, u8),
    row_buf: &mut [u8],
) {
    let bpp   = fb.bytes_pp() as usize;
    let pitch = fb.pitch as usize;
    let w     = fb.width as usize;
    let rb    = fb.r_byte();
    let gb    = fb.g_byte();
    let bb    = fb.b_byte();
    // ملء المخزن بالبكسلات
    for col in 0..w {
        let off = col * bpp;
        if off + bpp > row_buf.len() { break; }
        for i in 0..bpp { row_buf[off + i] = 0; }
        if rb < bpp { row_buf[off + rb] = color.0; }
        if gb < bpp { row_buf[off + gb] = color.1; }
        if bb < bpp { row_buf[off + bb] = color.2; }
    }
    let dst = row * pitch;
    draw_fb(&row_buf[..pitch.min(row_buf.len())], dst);
}

/// مسح الشاشة كاملاً بلون خلفية محدد
///
/// يُرسل 2000 استدعاء SYS_DRAW — TODO Phase 5: تعويض بـ SYS_CLEAR batch
pub fn clear_screen(bg: u8) -> u64 {
    for row in 0..25usize {
        for col in 0..80usize {
            draw(col, row, b' ', 0x0F, bg);
        }
    }
    0
}

/// عدد الإطارات الحرة في PMM — نسخة الاختبار فقط
/// \u0627\u0644\u062a\u0631\u0645\u064a\u0632:
///   `Ok(Some(sc))` \u2190 scancode \u062c\u062f\u064a\u062f (0x01..=0xFF)
///   `Ok(None)`     \u2190 \u0644\u0627 \u0628\u064a\u0627\u0646\u0627\u062a \u062d\u0627\u0644\u064a\u0627\u064b (0x100)
///   `Err(code)`    \u2190 EACCES \u0623\u0648 \u062e\u0637\u0623 (\u2265 1<<63)
pub fn read_key() -> Result<Option<u8>, u64> {
    let r = syscall0(SYS_READ_KEY);
    if r >= (1u64 << 63) { return Err(r); }
    if r <= 0xFF { return Ok(Some(r as u8)); }
    // r == 0x100 → None
    Ok(None)
}

/// \u0641\u062d\u0635 \u0635\u062d\u0629 arg translation \u2014 \u0646\u0633\u062e\u0629 \u0627\u0644\u0627\u062e\u062a\u0628\u0627\u0631 \u0641\u0642\u0637
/// \u064a\u062a\u062d\u0642\u0642 \u0645\u0646 \u0648\u0635\u0648\u0644 r10 (\u062e\u0635\u0648\u0635\u0627\u064b arg4) \u0644\u0644\u0643\u0631\u0646\u0644 \u0628\u0634\u0643\u0644 \u0635\u062d\u064a\u062d
#[cfg(feature = "abi-selftest")]
pub fn arg_echo(a1: u64, a2: u64, a3: u64, a4: u64) -> u64 {
    let n: u64;
    unsafe {
        core::arch::asm!("syscall",
            inlateout("rax") SYS_ARG_ECHO => n,
            in("rdi") a1,
            in("rsi") a2,
            in("rdx") a3,
            in("r10") a4,     // arg4 \u0639\u0628\u0631 r10 (Linux ABI \u0644\u0644\u0643\u0631\u0646\u0644 \u0647\u0630\u0627)
            out("rcx") _,
            out("r11") _,
            out("r8")  _,
            out("r9")  _,
            options(nostack),
        );
    }
    n
}

/// \u0639\u062f\u0627\u062f context switches \u0627\u0644\u0646\u0627\u062a\u062c\u0629 \u0639\u0646 yield \u2014 \u0646\u0633\u062e\u0629 \u0627\u0644\u0627\u062e\u062a\u0628\u0627\u0631 \u0641\u0642\u0637
#[cfg(feature = "abi-selftest")]
pub fn get_switch_count() -> u64 {
    syscall0(SYS_GET_SWITCH_COUNT)
}
/// عدد الإطارات الحرة في PMM — نسخة الاختبار فقط
#[cfg(feature = "abi-selftest")]
pub fn free_frames() -> u64 {
    syscall0(SYS_FREE_FRAMES)
}


/// تعبئة مستطيل بلون صلب عبر kernel مباشرةً (Phase 5 compositor)
/// x,y = موضع الزاوية العلوية اليسرى (بكسل)
/// w,h = العرض والارتفاع (بكسل)  
/// r,g,b = اللون
#[inline]
pub fn fill_fb_rect(x: u16, y: u16, w: u16, h: u16, r: u8, g: u8, b: u8) -> u64 {
    let pos   = (x as u64) | ((y as u64) << 16);
    let size  = (w as u64) | ((h as u64) << 16);
    let color = (r as u64) | ((g as u64) << 8) | ((b as u64) << 16);
    syscall3(SYS_FILL_FB_RECT, pos, size, color)
}

// ══════════════════════════════════════════════════════════════
//  ⑦⑧⑨⑮⑰ — IRQ, SHM, MMAP, DMA, PORT_IO, DEV_MAP
// ══════════════════════════════════════════════════════════════

// ── أرقام Syscalls الإضافية ──────────────────────────────────
pub const SYS_SIGNAL:      u64 = 14;
pub const SYS_WAIT_SIGNAL: u64 = 15;
pub const SYS_IRQ_LISTEN:  u64 = 16;
pub const SYS_IRQ_ACK:     u64 = 17;
pub const SYS_PORT_IO:     u64 = 18;
pub const SYS_DEV_MAP:     u64 = 19;
pub const SYS_SHM_CREATE:  u64 = 20;
pub const SYS_SHM_MAP:     u64 = 21;
pub const SYS_SHM_GRANT:   u64 = 22;
pub const SYS_SHM_UNMAP:   u64 = 23;
pub const SYS_SET_PRIORITY: u64 = 24;
pub const SYS_GET_PRIORITY: u64 = 25;
pub const SYS_MMAP:        u64 = 26;
pub const SYS_MUNMAP:      u64 = 27;
pub const SYS_DMA_ALLOC:   u64 = 28; // ⑰ NVMe DMA

// ── Signal ───────────────────────────────────────────────────

/// إرسال إشارة لعملية أخرى
#[inline]
pub fn signal(pid: u64, bits: u64) -> u64 {
    syscall2(SYS_SIGNAL, pid, bits)
}

/// انتظار إشارة (يحظر حتى بت واحد على الأقل مُفعَّل)
#[inline]
pub fn wait_signal(mask: u64) -> u64 {
    syscall1(SYS_WAIT_SIGNAL, mask)
}

// ── IRQ ──────────────────────────────────────────────────────

/// تسجيل العملية لاستقبال إشارة عند IRQ/MSI n
/// - irq: 1..15 (PIC) أو 32..63 (MSI)
/// - signal_bit: bit واحدة فقط
#[inline]
pub fn irq_listen(irq: u64, signal_bit: u64) -> u64 {
    syscall2(SYS_IRQ_LISTEN, irq, signal_bit)
}

/// إعادة تفعيل IRQ n بعد المعالجة
#[inline]
pub fn irq_ack(irq: u64) -> u64 {
    syscall1(SYS_IRQ_ACK, irq)
}

// ── Port I/O (8-bit) ─────────────────────────────────────────

/// قراءة/كتابة منفذ I/O (8-bit)
/// is_write=true: كتابة val, false: قراءة → returns value
#[inline]
pub fn port_io(port: u16, val: u8, is_write: bool) -> u64 {
    syscall4(SYS_PORT_IO, port as u64, val as u64,
             is_write as u64, 0) // width=0 → 8-bit
}

/// قراءة/كتابة منفذ I/O (32-bit) — ⑰ PCI Config Space
#[inline]
pub fn port_io32(port: u64, val: u64, is_write: bool) -> u64 {
    syscall4(SYS_PORT_IO, port, val, is_write as u64, 2) // width=2 → 32-bit
}

// ── Device Map (MMIO) ────────────────────────────────────────

/// ربط MMIO region بفضاء العملية
/// Returns: عنوان افتراضي أو u64::MAX
#[inline]
pub fn dev_map(phys_addr: u64, size: u64, virt_hint: u64) -> u64 {
    syscall3(SYS_DEV_MAP, phys_addr, size, virt_hint)
}

// ── DMA Allocation ───────────────────────────────────────────

/// تخصيص ذاكرة DMA متصلة فيزيائياً — ⑰ NVMe
/// - page_count: عدد الصفحات (max 64)
/// - out_phys: مؤشر لكتابة العنوان الفيزيائي
/// Returns: عنوان افتراضي أو u64::MAX
#[inline]
pub fn dma_alloc(page_count: u64, out_phys: &mut u64) -> u64 {
    syscall2(SYS_DMA_ALLOC, page_count, out_phys as *mut u64 as u64)
}

// ── MMAP ──────────────────────────────────────────────────────

/// حجز ذاكرة ديناميكية في فضاء المستخدم — ⑮
/// ② إصلاح: النواة تتوقع (addr_hint, size, prot) — كان مقلوباً
#[inline]
pub fn mmap(size: u64, prot: u64, addr_hint: u64) -> u64 {
    syscall3(SYS_MMAP, addr_hint, size, prot)
}

/// تحرير ذاكرة ديناميكية — ⑮
#[inline]
pub fn munmap(addr: u64, size: u64) -> u64 {
    syscall2(SYS_MUNMAP, addr, size)
}

// ── SHM ──────────────────────────────────────────────────────

/// إنشاء منطقة ذاكرة مشتركة
#[inline]
pub fn shm_create(pages: u64) -> u64 {
    syscall1(SYS_SHM_CREATE, pages)
}

/// ربط SHM بفضاء العملية
#[inline]
pub fn shm_map(handle: u64, virt_hint: u64, writable: bool) -> u64 {
    syscall3(SYS_SHM_MAP, handle, virt_hint, writable as u64)
}

/// منح صلاحية SHM لعملية أخرى
#[inline]
pub fn shm_grant(handle: u64, target_pid: u64, virt_hint: u64, writable: bool) -> u64 {
    syscall4(SYS_SHM_GRANT, handle, target_pid, virt_hint, writable as u64)
}

/// فك ربط SHM
#[inline]
pub fn shm_unmap(handle: u64) -> u64 {
    syscall1(SYS_SHM_UNMAP, handle)
}

// ── syscall4 helper ───────────────────────────────────────────

/// استدعاء نظام بـ 4 معاملات
#[inline]
pub fn syscall4(num: u64, arg1: u64, arg2: u64, arg3: u64, arg4: u64) -> u64 {
    let ret: u64;
    unsafe {
        core::arch::asm!(
            "syscall",
            inlateout("rax") num => ret,
            in("rdi") arg1,
            in("rsi") arg2,
            in("rdx") arg3,
            in("r10") arg4,
            out("rcx") _,
            out("r11") _,
            options(nostack),
        );
    }
    ret
}

// ── VFS Client Helpers (IPC wrappers) ─────────────────────────
// open/read/write/close → رسائل IPC لـ vfs_server (لا syscalls في النواة)

/// رقم منفذ vfs_server (ثابت، مُعيَّن من init)
pub const VFS_SERVER_PORT: usize = 4;

pub const VFS_OPEN:  u8 = 1;
pub const VFS_READ:  u8 = 2;
pub const VFS_WRITE: u8 = 3;
pub const VFS_CLOSE: u8 = 4;

/// opens a file — returns handle or u64::MAX
pub fn vfs_open(path: &[u8]) -> u64 {
    let mut msg = [0u8; 128];
    msg[0] = VFS_OPEN;
    let n = path.len().min(127);
    msg[1..1+n].copy_from_slice(&path[..n]);
    send(VFS_SERVER_PORT, &msg[..1+n]);
    let mut reply = [0u8; 16];
    let _ = recv(&mut reply);
    u64::from_le_bytes([
        reply[0], reply[1], reply[2], reply[3],
        reply[4], reply[5], reply[6], reply[7],
    ])
}

/// reads bytes from an open file handle
pub fn vfs_read(handle: u64, buf: &mut [u8]) -> i64 {
    let mut msg = [0u8; 16];
    msg[0] = VFS_READ;
    msg[1..9].copy_from_slice(&handle.to_le_bytes());
    send(VFS_SERVER_PORT, &msg[..9]);
    recv(buf).unwrap_or(0) as i64
}

/// closes a file handle
pub fn vfs_close(handle: u64) {
    let mut msg = [0u8; 9];
    msg[0] = VFS_CLOSE;
    msg[1..9].copy_from_slice(&handle.to_le_bytes());
    send(VFS_SERVER_PORT, &msg);
}

// ══════════════════════════════════════════════════════════════
//  ⑱ Name Server — ns_register, ns_lookup, port_connect
// ══════════════════════════════════════════════════════════════

pub const SYS_PORT_CONNECT: u64 = 29;
pub const SYS_REBOOT:       u64 = 30;  // Phase 37-D
pub const SYS_SHUTDOWN:     u64 = 31;  // Phase 37-D

// Directory Port: ports[1] = name_server (ثابت في كل عملية)
pub const NS_PORT: usize = 1;

pub const NS_REGISTER:     u8 = 1;
pub const NS_LOOKUP:       u8 = 2;
pub const NS_ACK:          u8 = 3;
pub const NS_ERR_FULL:     u8 = 4;
pub const NS_ERR_NOTFOUND: u8 = 5;

pub const NS_MSG_SIZE: usize = 48;

/// تسجيل الخدمة الحالية في Name Server
/// - name: اسم الخدمة (max 32 bytes)
/// - port_idx: رقم المنفذ الذي يستمع عليه
pub fn ns_register(name: &[u8], port_idx: u8) -> bool {
    let mut msg = [0u8; NS_MSG_SIZE];
    msg[0] = NS_REGISTER;
    let n = name.len().min(32);
    msg[1..1+n].copy_from_slice(&name[..n]);
    msg[33] = port_idx;
    let r = send(NS_PORT, &msg);
    if r == u64::MAX { return false; }
    // انتظر ACK
    let mut reply = [0u8; NS_MSG_SIZE];
    let _ = recv(&mut reply);
    reply[0] == NS_ACK
}

/// البحث عن خدمة في Name Server
/// Returns: (target_slot, port_idx) أو None
pub fn ns_lookup(name: &[u8]) -> Option<(u64, u8)> {
    let mut msg = [0u8; NS_MSG_SIZE];
    msg[0] = NS_LOOKUP;
    let n = name.len().min(32);
    msg[1..1+n].copy_from_slice(&name[..n]);
    let r = send(NS_PORT, &msg);
    if r == u64::MAX { return None; }
    // انتظر رد
    let mut reply = [0u8; NS_MSG_SIZE];
    let _ = recv(&mut reply);
    if reply[0] != NS_ACK { return None; }
    let slot = u64::from_le_bytes([
        reply[1], reply[2], reply[3], reply[4],
        reply[5], reply[6], reply[7], reply[8],
    ]);
    Some((slot, reply[9]))
}

/// ربط منفذ جديد للاتصال بـ target_slot (عبر Name Server lookup)
/// Returns: port_index في ports[] الخاصة بالعملية الحالية، أو u64::MAX
pub fn port_connect(target_slot: u64) -> u64 {
    syscall1(SYS_PORT_CONNECT, target_slot)
}

/// نمط شائع: lookup ثم connect في خطوة واحدة
/// Returns: port_index جاهز للإرسال، أو u64::MAX
pub fn ns_connect(service_name: &[u8]) -> u64 {
    match ns_lookup(service_name) {
        Some((slot, _port_idx)) => port_connect(slot),
        None => u64::MAX,
    }
}

// ─────────────────────────────────────────────────────────────
//  Phase 36: Zero-Copy Framebuffer Direct Mapping
// ─────────────────────────────────────────────────────────────

/// ربط ذاكرة الشاشة مباشرةً في فضاء المستخدم (استدعاء واحد عند الإقلاع)
///
/// - `virt_hint`: العنوان الافتراضي المقترح (مثلاً `0x4000_0000`)
/// - يُعيد مؤشراً `*mut u32` يمكن الكتابة فيه مباشرة كبكسلات
/// - يُعيد `null` عند الفشل (لا يوجد FB، أو التعيين فشل)
///
/// الاستخدام:
/// ```
/// let fb_ptr = sys::map_framebuffer(0x4000_0000);
/// if !fb_ptr.is_null() {
///     unsafe { fb_ptr.add(y * pitch_px + x).write_volatile(0x00FF_FF00); }
/// }
/// ```
pub fn map_framebuffer(virt_hint: u64) -> *mut u32 {
    let mut fb = FbInfo::zeroed();
    if !get_fb_info(&mut fb) {
        return core::ptr::null_mut();
    }
    if fb.width == 0 || fb.height == 0 {
        return core::ptr::null_mut();
    }
    let phys = fb.phys_addr();
    if phys == 0 {
        return core::ptr::null_mut();
    }
    let size = fb.total_bytes() as u64;
    if size == 0 {
        return core::ptr::null_mut();
    }
    let virt = dev_map(phys, size, virt_hint);
    if virt == u64::MAX || virt == 0 {
        return core::ptr::null_mut();
    }
    virt as *mut u32
}

/// Phase 37-D: إعادة تشغيل الجهاز (يتطلب PID 1)
pub fn reboot() -> u64 {
    syscall0(SYS_REBOOT)
}

/// Phase 37-D: إطفاء الجهاز عبر ACPI S5 (يتطلب PID 1)
pub fn shutdown() -> u64 {
    syscall0(SYS_SHUTDOWN)
}

// ── Phase 38-C: SYS_WAITPID ───────────────────────────────────────────
pub const SYS_WAITPID: u64 = 32;

/// انتظار خروج عملية ابن بـ PID محدد.
///
/// يحظر المستدعي حتى تنتهي العملية target_pid.
/// يعود بـ `(exit_code, exit_signal)`:
/// - `exit_code`: رمز الخروج الذي مرره الابن لـ SYS_EXIT
/// - `exit_signal`: 0=طبيعي, 1=قُتل بـ PageFault, 2=قُتل خارجياً
/// - يعود (u64::MAX, 0) إذا كان PID غير موجود
pub fn waitpid(target_pid: u64) -> (u64, u64) {
    let raw = syscall1(SYS_WAITPID, target_pid);
    if raw == u64::MAX {
        return (u64::MAX, 0);
    }
    let code   = raw >> 8;
    let signal = raw & 0xFF;
    (code, signal)
}
