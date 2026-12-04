//! badptr：欠账⑤攻击重放 + 杀服务实验（M5a）。
//! 攻击面 1（内核直写）：sys_write(1, NULL, 16)——翻译 Option 化 → -1，内核无恙。
//! 场景 B（KILL_EXPERIMENT=true）：先发 DIE 杀死 uartd，再发一条 IPC 消息——
//! 该消息永无 ACK，本进程冻死在 recv-ack 上；其余进程与内核照常
//! （欠账⑧微内核答案的前半：爆炸半径=请求方，关机判定失效——复活协议 M5b）。

#![no_std]
#![no_main]

use userapp::{chan_send, exit, getpid, syscall, uart_puts, HCHAN, OP_DIE};

const KILL_EXPERIMENT: bool = false; // 场景开关：true 需单独构建并预期不关机（EXIT=124）

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    uart_puts("badptr: firing kernel-direct sys_write(1, NULL, 16) — debt-5 attack\n");
    let ret = syscall(64, 1, 0x0, 16);
    if ret == -1 {
        uart_puts("badptr: returned -1 — kernel alive, debt-5 defense works\n");
    } else {
        uart_puts("badptr: UNEXPECTED return\n");
    }
    if KILL_EXPERIMENT {
        chan_send(HCHAN, OP_DIE, getpid() as usize, 0); // 杀服务
        uart_puts("badptr: post-mortem message — no service alive to ack this\n"); // 冻死于此
    }
    exit(0);
}
