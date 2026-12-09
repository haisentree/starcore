# starcore 构建入口（照搬清单第 1 项：rCore 构建管线，starcore 命名）
TARGET   := riscv64gc-unknown-none-elf
MODE     := release
KERNEL_ELF := kernel/target/$(TARGET)/$(MODE)/kernel
KERNEL_BIN := $(KERNEL_ELF).bin
BOOTLOADER := bootloader/rustsbi-qemu.bin
ENTRY_PA := 0x80200000

QEMU     := qemu-system-riscv64

.PHONY: build kernel run disasm clean env

env:
	@rustup target list --installed | grep -q "^$(TARGET)" || rustup target add $(TARGET)
	@command -v rust-objcopy >/dev/null || cargo install cargo-binutils

kernel:
	@cd kernel && cargo build --release

userapp: env
	@cd userapp && cargo build --release

build: env userapp $(KERNEL_BIN)

$(KERNEL_BIN): kernel
	@rust-objcopy --strip-all $(KERNEL_ELF) -O binary $(KERNEL_BIN)

run: build
	@$(QEMU) -machine virt -serial stdio -display none \
		-bios $(BOOTLOADER) \
		-device loader,file=$(KERNEL_BIN),addr=$(ENTRY_PA)

disasm: $(KERNEL_BIN)
	@rust-objdump -S $(KERNEL_ELF) | less

clean:
	@cd kernel && cargo clean
	@cd userapp && cargo clean
