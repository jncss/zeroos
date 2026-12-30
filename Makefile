ELF     := target/aarch64-unknown-none-softfloat/release/zeroos
IMG     := build/kernel8.img
SDCARD  := build/sdcard
FW_URL  := https://github.com/raspberrypi/firmware/raw/stable/boot
FW      := $(addprefix build/firmware/,bootcode.bin start.elf fixup.dat)

HOST    := $(shell rustc -vV | sed -n 's/^host: //p')
LLVM    := $(shell rustc --print sysroot)/lib/rustlib/$(HOST)/bin

# Targeta per a QEMU: una partició FAT32 de 63 MB amb el kernel i config.txt.
SDIMG   := build/sd.img

.PHONY: all qemu sdcard objdump clean FORCE

all: $(IMG)

# Cargo ja sap què cal recompilar; per això s'executa sempre.
$(ELF): FORCE
	cargo build --release

$(IMG): $(ELF)
	@mkdir -p $(@D)
	$(LLVM)/llvm-objcopy --strip-all -O binary $< $@

# La pantalla HDMI surt en una finestra i la UART al terminal. Sense escriptori:
# make qemu QEMU_DISPLAY=none
QEMU_DISPLAY ?= gtk

# raspi3ap és la màquina de QEMU més semblant: mateix SoC i 512 MB de RAM.
qemu: $(IMG) $(SDIMG)
	qemu-system-aarch64 -M raspi3ap -kernel $< -drive file=$(SDIMG),if=sd,format=raw -display $(QEMU_DISPLAY) -serial mon:stdio

$(SDIMG): $(IMG) sd/config.txt
	rm -f $@
	truncate -s 64M $@
	echo 'start=2048, type=c' | sfdisk -q $@
	mkfs.fat -F 32 --offset 2048 $@ 64512 > /dev/null
	mcopy -i $@@@1M $^ ::/

# Deixa a build/sdcard tot el que s'ha de copiar a la microSD.
sdcard: $(IMG) $(FW)
	@mkdir -p $(SDCARD)
	cp $(IMG) $(FW) sd/config.txt $(SDCARD)/
	@ls -l $(SDCARD)

build/firmware/%:
	@mkdir -p $(@D)
	curl -fL --no-progress-meter -o $@.tmp $(FW_URL)/$*
	mv $@.tmp $@

objdump: $(ELF)
	$(LLVM)/llvm-objdump -d --demangle $<

clean:
	cargo clean
	rm -rf build
