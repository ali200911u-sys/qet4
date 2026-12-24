// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// ipc/src/port.rs
//
// IpcPort — قناة اتصال بين عمليتين
// ===================================
// كل عملية تملك MAX_PORTS منفذاً يربط فهرساً محلياً بـ slot العملية الهدف

/// أقصى عدد منافذ لكل عملية
pub const MAX_PORTS: usize = 128;

/// منفذ IPC فردي
#[derive(Clone, Copy)]
pub struct IpcPort {
    /// slot العملية الهدف في جدول العمليات
    pub target_slot: usize,
    /// هل المنفذ مربوط ومفعّل؟
    pub active: bool,
}

impl IpcPort {
    pub const fn empty() -> Self {
        IpcPort { target_slot: 0, active: false }
    }

    pub const fn new(target_slot: usize) -> Self {
        IpcPort { target_slot, active: true }
    }
}

/// جدول منافذ عملية واحدة
pub struct PortTable {
    ports: [IpcPort; MAX_PORTS],
}

impl PortTable {
    /// جدول فارغ — كل المنافذ غير مفعّلة
    pub const fn empty() -> Self {
        const NONE: IpcPort = IpcPort::empty();
        PortTable { ports: [NONE; MAX_PORTS] }
    }

    /// ربط منفذ بـ slot عملية هدف
    pub fn bind(&mut self, port_idx: usize, target_slot: usize)
        -> Result<(), crate::error::IpcError>
    {
        if port_idx >= MAX_PORTS {
            return Err(crate::error::IpcError::PortOutOfRange);
        }
        self.ports[port_idx] = IpcPort::new(target_slot);
        Ok(())
    }

    /// حل عنوان المنفذ → slot الهدف
    ///
    /// يُرجع `Some(target_slot)` إذا كان المنفذ مفعّلاً
    pub fn resolve(&self, port_idx: usize)
        -> Result<usize, crate::error::IpcError>
    {
        if port_idx >= MAX_PORTS {
            return Err(crate::error::IpcError::PortOutOfRange);
        }
        let port = &self.ports[port_idx];
        if !port.active {
            return Err(crate::error::IpcError::PortNotBound);
        }
        Ok(port.target_slot)
    }

    /// إلغاء ربط منفذ
    pub fn unbind(&mut self, port_idx: usize)
        -> Result<(), crate::error::IpcError>
    {
        if port_idx >= MAX_PORTS {
            return Err(crate::error::IpcError::PortOutOfRange);
        }
        self.ports[port_idx] = IpcPort::empty();
        Ok(())
    }

    /// هل المنفذ مفعّل؟
    pub fn is_active(&self, port_idx: usize) -> bool {
        port_idx < MAX_PORTS && self.ports[port_idx].active
    }
}
