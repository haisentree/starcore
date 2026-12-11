//! shell：最小系统闭环的主角（M5b）——输入 → 命令 → spawn → 输出 → 收尸 → 提示符。
//! 数据面：行来自 uartd（OP_RXLINE，数据在 comm 页）；事件面：HACK 通道复用
//! （RXLINE 与 CHILD_EXIT 同队列，op 区分）。命令表 = 内核 APP 表的用户侧镜像。

#![no_std]
#![no_main]

use userapp::{
    chan_recv, chan_send, exit, pump_pending, spawn_app, uart_puts, HCHAN, HACK, OP_ACK,
    OP_CHILD_EXIT, OP_DIE, OP_RXLINE, RX_SLOT_OFF, SHARED_COMM_VA,
};

const APPS: [&str; 4] = ["hello", "badptr", "wildpage", "deadloop"];

fn eq(line: &[u8], name: &str) -> bool {
    let nb = name.as_bytes();
    line.len() == nb.len() && line.iter().zip(nb.iter()).all(|(a, b)| a == b)
}

fn puts_num(prefix: &str, v: isize, suffix: &str) {
    let mut buf = [0u8; 64];
    let mut n = 0;
    for b in prefix.as_bytes() {
        buf[n] = *b;
        n += 1;
    }
    let (neg, mag) = if v < 0 { (true, -(v as i64) as usize) } else { (false, v as usize) };
    if neg {
        buf[n] = b'-';
        n += 1;
    }
    let mut digits = [0u8; 20];
    let mut dn = 0;
    let mut m = mag;
    if m == 0 {
        digits[0] = b'0';
        dn = 1;
    }
    while m > 0 {
        digits[dn] = b'0' + (m % 10) as u8;
        dn += 1;
        m /= 10;
    }
    while dn > 0 {
        dn -= 1;
        buf[n] = digits[dn];
        n += 1;
    }
    for b in suffix.as_bytes() {
        buf[n] = *b;
        n += 1;
    }
    if let Ok(s) = core::str::from_utf8(&buf[..n]) {
        uart_puts(s);
    }
}

fn prompt() {
    uart_puts("shell> ");
}

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    uart_puts(
        "[shell] minimal closed loop — commands: hello | badptr | wildpage | deadloop | exit\n",
    );
    prompt();
    let mut msg = [0u64; 3];
    let mut line = [0u8; 128];
    loop {
        // 优先消费 uart_puts 等待期保全的 stash（RX 死亡案修复），空则阻塞 recv
        let got = pump_pending(msg.as_mut_ptr());
        if !got && chan_recv(HACK, msg.as_mut_ptr()) != 0 {
            uart_puts("[shell] channel dead — exiting\n");
            exit(-1);
        }
        let op = msg[0] as usize;
        match op {
            OP_RXLINE => {
                let seq = msg[1] as usize;
                let len = (msg[2] as usize).min(128);
                unsafe {
                    let src = (SHARED_COMM_VA + RX_SLOT_OFF) as *const u8;
                    for i in 0..len {
                        line[i] = src.add(i).read_volatile();
                    }
                }
                // 先 ACK 释放 uartd 行缓冲（M5a 单缓冲竞态教训的对称应用），再执行命令
                chan_send(HCHAN, OP_ACK, seq, 0);
                let l = &line[..len];
                if eq(l, "exit") {
                    uart_puts("[shell] bye — telling uartd to power down\n");
                    chan_send(HCHAN, OP_DIE, 0, 0); // 关灯：uartd 退出 → 全退 → 干净关机
                    exit(0);
                }
                let mut id: Option<usize> = None;
                for (i, name) in APPS.iter().enumerate() {
                    if eq(l, name) {
                        id = Some(i);
                    }
                }
                match id {
                    Some(i) => {
                        let pid = spawn_app(i);
                        if pid < 0 {
                            puts_num("[shell] spawn failed (app_id=", i as isize, ")\n");
                            prompt();
                        }
                        // exit 通知异步到达（OP_CHILD_EXIT 分支打印 + 提示符）
                    }
                    None => {
                        uart_puts("[shell] unknown command — try: hello/badptr/wildpage/deadloop/exit\n");
                        prompt();
                    }
                }
            }
            OP_CHILD_EXIT => {
                let pid = msg[1] as isize;
                let code = msg[2] as isize;
                puts_num("[shell] child pid=", pid, " exited, code=");
                puts_num("", code, "\n");
                prompt();
            }
            _ => {}
        }
    }
}
