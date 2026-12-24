// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Req #3 & #63 — Per-CPU O(1) Run Queue (64-Priority Lockless Bitmap)
///
/// ## البنية
/// `LocalRunQueue` تحتوي على:
///   - `bitmap: u64`  — bit i=1 يعني قائمة الأولوية i غير فارغة (MAX_PRIORITY=64)
///   - `heads: [usize; 64]` — رأس القائمة الحلقية لكل مستوى أولوية (slot رقم العملية)
///   - `nexts: [usize; MAX_TASKS]` — مؤشر "التالي" في القائمة الحلقية
///   - `in_queue: [bool; MAX_TASKS]` — هل الـ slot مُدرج؟ (لمنع التكرار)
///
/// ## الخوارزمية O(1) — Req #63
///   - `enqueue(slot, prio)`: bitmap |= 1<<prio, أضف slot لنهاية القائمة الحلقية
///   - `pick_next(cur_slot)`: `trailing_zeros(bitmap)` → تعليمة BSFQ عتادية في دورة واحدة!
///     → prio → قرأ heads[prio] → Round-Robin
///   - `remove(slot)`: أُزِل من قائمته، امسح bit إن أصبحت فارغة
///
/// ## السلامة
///   `LocalRunQueue` محمية بـ SCHED_LOCK (نفس القفل الموجود) — لا قفل إضافي.

use super::task::MAX_TASKS;

// Req #63: توسيع من 16 إلى 64 أولوية — bitmap u32→u64 → تعليمة BSFQ في دورة واحدة
pub const MAX_PRIORITY: usize = 64;

/// قائمة جري per-CPU — محمية بـ SCHED_LOCK الخارجية
pub struct LocalRunQueue {
    /// بت i = 1 يعني قائمة الأولوية i غير فارغة
    pub bitmap: u64,
    /// رأس القائمة الحلقية لكل مستوى أولوية (usize::MAX = فارغة)
    heads: [usize; MAX_PRIORITY],
    /// nexts[slot] = الـ slot التالي في القائمة الدائرية ثنائية الربط
    nexts: [usize; MAX_TASKS],
    /// prevs[slot] = الـ slot السابق في القائمة الدائرية ثنائية الربط — [NQ1] O(1) remove
    prevs: [usize; MAX_TASKS],
    /// هل الـ slot مُدرج؟ (pub للمزامنة في tick_inner)
    pub in_queue: [bool; MAX_TASKS],
    /// الأولوية الحالية لكل slot (لمعرفة قائمة إزالته)
    prios: [u8; MAX_TASKS],
}

impl LocalRunQueue {
    pub const fn new() -> Self {
        LocalRunQueue {
            bitmap: 0,
            heads:    [usize::MAX; MAX_PRIORITY],
            nexts:    [usize::MAX; MAX_TASKS],
            prevs:    [usize::MAX; MAX_TASKS],
            in_queue: [false; MAX_TASKS],
            prios:    [63u8; MAX_TASKS], // Req #63: أقصى أولوية = 63 (بدلاً من 15)
        }
    }

    /// أُدرِج slot في نهاية قائمة الأولوية prio — O(1) بفضل الربط الثنائي [NQ1]
    pub fn enqueue(&mut self, slot: usize, prio: u8) {
        if slot >= MAX_TASKS { return; }
        if self.in_queue[slot] { return; } // لا تكرار

        let p = prio.min(63) as usize;
        self.prios[slot] = p as u8;
        self.in_queue[slot] = true;
        self.bitmap |= 1u64 << p;

        let head = self.heads[p];
        if head == usize::MAX {
            // القائمة فارغة — slot يشير لنفسه (حلقة وحيدة)
            self.nexts[slot] = slot;
            self.prevs[slot] = slot;
            self.heads[p] = slot;
        } else {
            // [NQ1] إدراج قبل head مباشرة (= نهاية القائمة) في O(1):
            // tail = prevs[head] — الربط الثنائي يُتيح الوصول الفوري للذيل
            let tail = self.prevs[head];
            self.nexts[tail] = slot;
            self.prevs[slot] = tail;
            self.nexts[slot] = head;
            self.prevs[head] = slot;
        }
    }

    /// أُزِل slot من قائمته — O(1) بفضل الربط الثنائي [NQ1]
    pub fn remove(&mut self, slot: usize) {
        if slot >= MAX_TASKS { return; }
        if !self.in_queue[slot] { return; }

        let p = self.prios[slot] as usize;
        self.in_queue[slot] = false;

        if self.nexts[slot] == slot {
            // الـ slot الوحيد في القائمة
            self.heads[p] = usize::MAX;
            self.bitmap &= !(1u64 << p);
        } else {
            // [NQ1] فك الربط المباشر O(1) — لا حاجة للبحث عن السابق
            let prev = self.prevs[slot];
            let next = self.nexts[slot];
            self.nexts[prev] = next;
            self.prevs[next] = prev;
            if self.heads[p] == slot {
                self.heads[p] = next;
            }
        }
        self.nexts[slot] = usize::MAX;
        self.prevs[slot] = usize::MAX;
    }

    /// اختر المهمة التالية بعد cur_slot ضمن أعلى أولوية (O(1))
    ///
    /// يعيد `None` إن لم يوجد أحد.
    /// إذا كان cur_slot هو الوحيد في أعلى مستوى أولوية → يعيد None (لا تبديل).
    pub fn pick_next(&mut self, cur_slot: usize) -> Option<usize> {
        if self.bitmap == 0 { return None; }

        // أعلى أولوية (أدنى bit مضبوط = أدنى رقم أولوية = أعلى تقديم)
        let best_prio = self.bitmap.trailing_zeros() as usize;
        let head = self.heads[best_prio];
        if head == usize::MAX { return None; }

        // Round-Robin: اختر التالي بعد cur_slot في نفس مستوى الأولوية
        // إن لم يكن cur_slot في هذا المستوى → ابدأ من head
        let start = if self.in_queue[cur_slot] && self.prios[cur_slot] as usize == best_prio {
            // ابدأ من التالي لـ cur_slot في الحلقة
            self.nexts[cur_slot]
        } else {
            head
        };

        if start == usize::MAX || start == cur_slot {
            return None; // لا تبديل — نفس العملية
        }

        Some(start)
    }

    /// إعادة بناء الـ bitmap من حالة المهام (للاسترداد بعد تغيير الحالة)
    pub fn is_empty(&self) -> bool {
        self.bitmap == 0
    }
}

