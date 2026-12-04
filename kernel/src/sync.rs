//! 单核同步原语 UPSafeCell（rCore ch4 同款，最小版）。
//! 单核 + 协作调度（M2 无抢占式内核切换）下，借用守卫即互斥。
//! M5 中断场景升级为关中断版（ch9 UPIntrFreeCell 经验，见 borrowing 6c）。

use core::cell::{RefCell, RefMut};

pub struct UPSafeCell<T> {
    inner: RefCell<T>,
}

unsafe impl<T> Sync for UPSafeCell<T> {}

impl<T> UPSafeCell<T> {
    pub unsafe fn new(value: T) -> Self {
        Self { inner: RefCell::new(value) }
    }

    /// Panic if the data has been borrowed.
    pub fn exclusive_access(&self) -> RefMut<'_, T> {
        self.inner.borrow_mut()
    }
}
