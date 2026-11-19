---
id: milestone-25
number: "25"
title: "المرحلة 25: حزمة qet4_ipc — صناديق بريد حلقية Ring Buffers بدون تخصيص ديناميكي"
date: "2026-10-25"
time: "05:11 PM"
timezone: "GMT+3"
tag: "core"
tag_label: "الاتصال (IPC)"
summary: "قنوات مراسلة سريعة ذات حجم ثابت بنمط FIFO الدائري للتراسل الآمن بين العمليات مع ضمان عدم الفيضان وحماية البيانات من الكتابة العشوائية."
---

# 🏆 Milestone: qet4_ipc — Pure IPC Ring Buffer
> **التاريخ:** 2026-10-25 | **المرحلة:** Phase 26

---

## 📌 الهدف

توفير صناديق بريد حلقية (Circular Ring Buffers) عالية الأداء وثابتة الحجم (`zero-alloc`) للتراسل بين عمليات المايكروكرنل، مع ضمان FIFO صارم، وحماية من الفيضان بدون كتابة صامتة.

---

## 🏗️ الهيكل المُنشأ

```
ipc/
├── src/
│   ├── message.rs  ← IpcMessage [u8;256] + sender_pid anti-spoofing
│   ├── mailbox.rs  ← Mailbox Ring Buffer FIFO (16 slots, wrap-around)
│   ├── port.rs     ← IpcPort + PortTable (bind/resolve/unbind)
│   ├── error.rs    ← IpcError (6 أنواع)
│   └── lib.rs      ← pub exports + 13 اختبار + 5 إثباتات Kani
├── SPEC.md / MILESTONE.md
├── test.sh / kani.sh / pack.sh
└── Cargo.toml (zero dependencies)
```

---

## ⚙️ الـ API

```rust
// الرسالة
IpcMessage::new(payload: &[u8], sender_pid: u64) -> Result<IpcMessage, IpcError>
IpcMessage::empty()                              -> IpcMessage
msg.payload()                                   -> &[u8]   // len bytes فقط

// صندوق البريد
Mailbox::empty()                   -> Mailbox
mb.push(msg)                       -> Result<(), IpcError>
mb.pop()                           -> Option<IpcMessage>
mb.peek()                          -> Option<&IpcMessage>
mb.clear()                         -> ()
mb.count() / mb.free() / mb.is_full() / mb.is_empty()

// المنافذ
PortTable::empty()                 -> PortTable
pt.bind(port_idx, target_slot)     -> Result<(), IpcError>
pt.resolve(port_idx)               -> Result<usize, IpcError>
pt.unbind(port_idx)                -> Result<(), IpcError>
```

---

## 🔑 الخوارزمية الحلقية

```
tail = (head + count) % MAILBOX_QUEUE_SIZE
push → queue[tail] = msg; count++
pop  → msg = queue[head]; head = (head+1)%N; count--
```

**لا كتابة صامتة:** `push` عند الامتلاء → `Err(QueueFull)` مباشرةً.

---

## 🧪 نتائج الاختبارات

**13/13 unit tests** ✅

| الاختبار | |
|----------|-|
| test_empty_mailbox | ✅ |
| test_push_pop_single | ✅ |
| test_fifo_order | ✅ |
| test_queue_full_no_overwrite | ✅ |
| test_circular_wrap_around | ✅ |
| test_pop_empty_returns_none | ✅ |
| test_peek_non_destructive | ✅ |
| test_clear_and_reuse | ✅ |
| test_message_too_long_rejected | ✅ |
| test_max_and_empty_messages | ✅ |
| test_mailbox_isolation | ✅ |
| test_port_bind_and_resolve | ✅ |
| test_count_accuracy | ✅ |

---

## 🔬 إثباتات Kani (5 — `ipc/kani.sh`)

| الإثبات | الضمان الرياضي |
|---------|----------------|
| `proof_fifo_invariant` | A ثم B → pop A ثم B دائماً |
| `proof_count_bounded` | count ∈ [0, 16] تحت أي توليفة |
| `proof_tail_in_bounds` | `(head+count)%N ∈ [0, N-1]` |
| `proof_no_silent_overwrite` | push ممتلئ لا يُعدّل البيانات |
| `proof_clear_determinism` | `clear()` → `pop() == None` |

---

## 🚀 كيفية التشغيل

```bash
bash ipc/test.sh   # 13 اختبار وحدة
bash ipc/kani.sh   # 5 إثباتات Kani (عند الطلب)
bash ipc/pack.sh   # تحزيم مع kernel/ipc/mod.rs
```
