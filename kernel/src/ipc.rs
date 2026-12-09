//! ipc 原语：同步 rendezvous 语义的有界信箱 channel（T5 ADR）。
//! send 满阻塞 / recv 空阻塞——由调度器 block/wakeup 兑现（M2 基建直接复用）。
//! 句柄随行字段预留（Vec<Handle>，M4b 启用传递语义）。
//! **红线：本文件 ≤500 行**（Mach 教训：IPC 层臃肿 = 微内核死刑）。

use crate::caps::Handle;
use crate::sync::UPSafeCell;
use crate::task::scheduler::{block_current, wakeup};
use crate::task::thread::Thread;
use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;

// M5a：4→16——单 channel 多客户端复用（uartd 消费前允许积压一批；
// 有界信箱的价值演示：app 先 send 后 exit、uartd 后消费，时序解耦）
pub const CHANNEL_CAP: usize = 16;

#[derive(Clone)]
pub struct Message {
    pub data: [usize; 4],
    #[allow(dead_code)] // 句柄随行预留（T5 欠账）：授权传递启用日前恒为空 Vec
    pub handles: Vec<Handle>, // 句柄随行（预留：M4b 启用授权传递）
}

impl Message {
    pub fn new(a: usize, b: usize, c: usize, d: usize) -> Self {
        Self { data: [a, b, c, d], handles: Vec::new() }
    }
}

struct ChannelInner {
    queue: VecDeque<Message>,
    send_wait: VecDeque<Arc<Thread>>,
    recv_wait: VecDeque<Arc<Thread>>,
}

pub struct Channel {
    inner: UPSafeCell<ChannelInner>,
}

impl Channel {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: unsafe {
                UPSafeCell::new(ChannelInner {
                    queue: VecDeque::new(),
                    send_wait: VecDeque::new(),
                    recv_wait: VecDeque::new(),
                })
            },
        })
    }

    /// ★非阻塞发送（M5b irq 桥专用）：有位则入队+叫醒接收者并返回 true；
    /// 满则原样返回 false——调用方（中断上下文）不睡眠，靠 PLIC 电平 pending
    /// 重试语义收敛（见 irq.rs 模块头）。
    pub fn try_send(&self, msg: Message) -> bool {
        let mut inner = self.inner.exclusive_access();
        if inner.queue.len() < CHANNEL_CAP {
            let woke = inner.recv_wait.pop_front();
            inner.queue.push_back(msg);
            drop(inner);
            if let Some(w) = woke {
                wakeup(w);
            }
            true
        } else {
            false
        }
    }

    /// 发送：队列有位则入队（并叫醒一个等待接收者）；队列满则睡在 send 队列。
    /// `me` = 当前线程（block 需要它挂进等待队列）。
    pub fn send(self: &Arc<Self>, msg: Message, me: &Arc<Thread>) {
        loop {
            let mut inner = self.inner.exclusive_access();
            if inner.queue.len() < CHANNEL_CAP {
                let woke = inner.recv_wait.pop_front();
                inner.queue.push_back(msg);
                drop(inner);
                if let Some(w) = woke {
                    wakeup(w); // 叫醒等接收的线程——消息已在队列里等它取
                }
                return;
            }
            inner.send_wait.push_back(me.clone());
            drop(inner);
            block_current(); // 满：睡（被 recv 取走消息后唤醒）
            // 醒来：重试循环（此刻队列必有空位——由 recv 的唤醒纪律保证）
        }
    }

    /// 接收：队列有消息则取走（并叫醒一个等待发送者腾位）；空则睡在 recv 队列。
    pub fn recv(self: &Arc<Self>, me: &Arc<Thread>) -> Option<Message> {
        loop {
            let mut inner = self.inner.exclusive_access();
            if let Some(msg) = inner.queue.pop_front() {
                let woke = inner.send_wait.pop_front();
                drop(inner);
                if let Some(w) = woke {
                    wakeup(w); // 腾出空位——叫醒一个被满阻塞的发送者
                }
                return Some(msg);
            }
            inner.recv_wait.push_back(me.clone());
            drop(inner);
            block_current(); // 空：睡（被 send 唤醒）
        }
    }
}
