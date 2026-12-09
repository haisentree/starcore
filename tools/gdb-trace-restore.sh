#!/bin/bash
# M4b 跳板链路单步取证（交互式两终端）
# 终端1: cd kernel && qemu-system-riscv64 -machine virt -serial stdio -display none \
#          -bios ../bootloader/rustsbi-qemu.bin \
#          -device loader,file=target/riscv64gc-unknown-none-elf/release/kernel.bin,addr=0x80200000 -s
# 终端2: bash tools/gdb-trace-restore.sh
gdb-multiarch -ex 'set arch riscv:rv64' \
  -ex 'file kernel/target/riscv64gc-unknown-none-elf/release/kernel' \
  -ex 'target remote localhost:1234' \
  -ex 'break *0x8020007e' \
  -ex 'continue' \
  -ex 'printf "AT __restore_user: s0=%#lx s1=%#lx pc=%#lx satp=%#lx stvec=%#lx\n", $s0, $s1, $pc, $satp, $stvec' \
  -ex 'stepi' -ex 'stepi' \
  -ex 'printf "a0=%#lx a1=%#lx pc=%#lx\n", $a0, $a1, $pc' \
  -ex 'stepi' \
  -ex 'printf "csrw satp: satp=%#lx pc=%#lx\n", $satp, $pc' \
  -ex 'stepi' \
  -ex 'printf "sfence: pc=%#lx\n", $pc' \
  -ex 'stepi' \
  -ex 'printf "sscratch=%#lx pc=%#lx\n", $sscratch, $pc' \
  -ex 'stepi' \
  -ex 'printf "sp=%#lx pc=%#lx\n", $sp, $pc' \
  -ex 'stepi' \
  -ex 'printf "t0=%#lx pc=%#lx\n", $t0, $pc' \
  -ex 'continue'
