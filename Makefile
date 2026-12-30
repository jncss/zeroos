TARGET  := target/aarch64-unknown-none-softfloat/release
ELF     := $(TARGET)/zeroos
IMG     := build/kernel8.img
NAMES   := $(basename $(notdir $(wildcard programs/src/bin/*.rs)))
PROGRAMS := $(NAMES:%=build/programs/%.elf)
SDCARD  := build/sdcard
FW_URL  := https://github.com/raspberrypi/firmware/raw/stable/boot
FW      := $(addprefix build/firmware/,bootcode.bin start.elf fixup.dat)
# Firmware del xip Wi-Fi, d'una versió fixada.
WIFI_URL := https://github.com/RPi-Distro/firmware-nonfree/raw/323b1ec66b69c7b8f0f5cfa47e282d085b2e129e/debian/added-firmware/brcm
WIFI     := $(addprefix build/wifi/brcmfmac43436-sdio.,bin txt clm_blob)

HOST    := $(shell rustc -vV | sed -n 's/^host: //p')
LLVM    := $(shell rustc --print sysroot)/lib/rustlib/$(HOST)/bin

# Targeta per a QEMU: una partició FAT32 de 63 MB amb el mateix que build/sdcard,
# tret del firmware.
SDIMG   := build/sd.img

.PHONY: all qemu sdcard objdump clean FORCE

all: $(IMG) $(PROGRAMS)

# Cargo ja sap què cal recompilar; per això s'executa sempre.
$(ELF) $(NAMES:%=$(TARGET)/%) &: FORCE
	cargo build --release --workspace

$(IMG): $(ELF)
	@mkdir -p $(@D)
	$(LLVM)/llvm-objcopy --strip-all -O binary $< $@

# Els programes que executa el kernel, sense la informació de depuració.
build/programs/%.elf: $(TARGET)/%
	@mkdir -p $(@D)
	$(LLVM)/llvm-objcopy --strip-all $< $@

# La pantalla HDMI surt en una finestra i la UART al terminal. Sense escriptori:
# make qemu QEMU_DISPLAY=none
QEMU_DISPLAY ?= gtk

# raspi3ap és la màquina de QEMU més semblant: mateix SoC i 512 MB de RAM.
qemu: $(IMG) $(SDIMG)
	qemu-system-aarch64 -M raspi3ap -kernel $< -drive file=$(SDIMG),if=sd,format=raw -display $(QEMU_DISPLAY) -serial mon:stdio

$(SDIMG): $(IMG) sd/config.txt $(PROGRAMS)
	rm -f $@
	truncate -s 64M $@
	echo 'start=2048, type=c' | sfdisk -q $@
	mkfs.fat -F 32 --offset 2048 $@ 64512 > /dev/null
	mcopy -i $@@@1M $(IMG) sd/config.txt ::/
	mmd -i $@@@1M ::/programs
	mcopy -i $@@@1M $(PROGRAMS) ::/programs/

# Deixa a build/sdcard tot el que s'ha de copiar a la microSD.
sdcard: $(IMG) $(PROGRAMS) $(FW) $(WIFI)
	@mkdir -p $(SDCARD)/programs $(SDCARD)/firmware
	cp $(IMG) $(FW) sd/config.txt sd/wifi-exemple.txt $(SDCARD)/
	cp $(PROGRAMS) $(SDCARD)/programs/
	cp $(WIFI) $(SDCARD)/firmware/
	@ls -l $(SDCARD) $(SDCARD)/programs $(SDCARD)/firmware

build/firmware/%:
	@mkdir -p $(@D)
	curl -fL --no-progress-meter -o $@.tmp $(FW_URL)/$*
	mv $@.tmp $@

build/wifi/%:
	@mkdir -p $(@D)
	curl -fL --no-progress-meter -o $@.tmp $(WIFI_URL)/$*
	mv $@.tmp $@

objdump: $(ELF)
	$(LLVM)/llvm-objdump -d --demangle $<

clean:
	cargo clean
	rm -rf build
