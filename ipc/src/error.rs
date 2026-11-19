// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// ipc/src/error.rs — أخطاء التراسل الصريحة

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpcError {
    /// صندوق البريد ممتلئ (16 رسالة)
    QueueFull,
    /// صندوق البريد فارغ
    QueueEmpty,
    /// الرسالة تتجاوز MAX_MSG_LEN = 256 بايت
    MessageTooLong,
    /// المنفذ غير مفعّل أو غير مربوط
    PortNotBound,
    /// فهرس المنفذ خارج النطاق (≥ MAX_PORTS)
    PortOutOfRange,
    /// الهدف المحدد في المنفذ غير موجود
    InvalidTarget,
}
