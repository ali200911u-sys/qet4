// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// ipc/src/message.rs
//
// IpcMessage — بنية الرسالة الفردية
// ===================================
// بافر ثابت 256 بايت + طول + هوية المرسل

use crate::error::IpcError;

/// الحجم الأقصى لبيانات الرسالة الواحدة
pub const MAX_MSG_LEN: usize = 256;

/// رسالة IPC واحدة — ثابتة الحجم، بدون alloc
///
/// `sender_pid` يُسجَّله الكرنل حصراً — لا تستطيع العملية تزويره
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IpcMessage {
    pub data:       [u8; MAX_MSG_LEN],
    pub len:        usize,
    pub sender_pid: u64,
}

impl IpcMessage {
    /// رسالة فارغة — الافتراضي لتهيئة المصفوفة
    pub const fn empty() -> Self {
        IpcMessage {
            data:       [0u8; MAX_MSG_LEN],
            len:        0,
            sender_pid: 0,
        }
    }

    /// إنشاء رسالة من شريحة بايتات وهوية مرسل
    ///
    /// # الأخطاء
    /// - `MessageTooLong` إذا كان `payload.len() > MAX_MSG_LEN`
    pub fn new(payload: &[u8], sender_pid: u64) -> Result<Self, IpcError> {
        if payload.len() > MAX_MSG_LEN {
            return Err(IpcError::MessageTooLong);
        }
        let mut msg = IpcMessage::empty();
        msg.data[..payload.len()].copy_from_slice(payload);
        msg.len = payload.len();
        msg.sender_pid = sender_pid;
        Ok(msg)
    }

    /// شريحة البيانات الفعلية (len بايت فقط)
    pub fn payload(&self) -> &[u8] {
        &self.data[..self.len]
    }
}
