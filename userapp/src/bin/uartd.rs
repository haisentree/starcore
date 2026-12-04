//! uartd：UART 服务进程（starcore 第一个驱动出核——M5a）。
//! 授权三件套（驱动的分歧篇的星核版）：
//!   ① MMIO 访问权：spawn 注入 0x1000_0000 页 U|RW 无主映射（内核不经手）；
//!   ② 数据面：共享通信页（客户端 VA 0x0200_0000 ↔ 本进程 BASE+pid*4096，同帧）；
//!   ③ 事件面：channel 句柄（HCHAN——M5b 换 irq: 桥订阅）。
//! 死相问卷（T8 ADR）：无状态（寄存器即状态）/死由 send 堆满发现/重建=重启再
//! bind（M5b reincarnation）/客户端得知=超时（M5b）——四问答答一半即出核门槛现状。

#![no_std]
#![no_main]

use userapp::{chan_recv, chan_send, exit, OP_ACK, OP_DIE};

const UART_BASE: usize = 0x1000_0000; // LSR=+5 bit5 THR 空
const UARTD_COMM_BASE: usize = 0x0300_0000; // 槽 = 客户端 pid（内核编排镜像）
const HCHAN: usize = 1usize << 48; // spawn 注入的首个句柄：req 通道
// 回程 ACK 句柄：本进程句柄表 idx = 客户端 pid - 1（内核按 spawn 顺序注入 ack 通道）；
// 客户端 pid 从 2 起 → idx 1..4。句柄 = (1<<48)|idx。
const hack: fn(usize) -> usize = |pid| (1usize << 48) | (pid - 1);

fn putb(b: u8) {
    unsafe {
        while ((*((UART_BASE + 5) as *const u8)) & 0x20) == 0 {
            core::hint::spin_loop();
        }
        (UART_BASE as *mut u8).write_volatile(b);
    }
}

/// init 期直写 MMIO（鸡生蛋纪律：初始化不依赖 IPC/中断——rCore 双模式开关的用户态版）
fn puts_direct(s: &str) {
    for b in s.as_bytes() {
        putb(*b);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    puts_direct("[uartd] up — uart MMIO (U|RW) granted, channel bound; serving\n");
    let mut msg = [0u64; 3];
    loop {
        if chan_recv(HCHAN, msg.as_mut_ptr()) != 0 {
            puts_direct("[uartd] recv error — exiting\n");
            exit(-1);
        }
        let op = msg[0] as usize;
        let pid = msg[1] as usize;
        let packed = msg[2] as usize;
        let seq = packed >> 16;
        let len = packed & 0xFFFF;
        if len > 4096 {
            puts_direct("[uartd] reject oversized request\n");
            continue;
        }
        // 从本 AS 的共享页映射读出客户端数据，直写 UART（写路径忙等——ch9 结论）
        let src = (UARTD_COMM_BASE + pid * 4096) as *const u8;
        unsafe {
            for i in 0..len {
                putb(src.add(i).read_volatile());
            }
        }
        if op == OP_DIE {
            puts_direct("[uartd] DIE — draining done, exiting\n");
            exit(0);
        }
        // 回执协议：处理完即 ACK（per-client 通道，seq 随行——客户端 ACK 前不覆写共享页）
        chan_send(hack(pid), OP_ACK, seq, 0);
    }
}
