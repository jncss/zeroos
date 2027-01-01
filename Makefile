TARGET  := target/aarch64-unknown-none-softfloat/release
ELF     := $(TARGET)/zeroos
IMG     := build/kernel8.img
# The same kernel as it goes on the card: it takes up 1.5 MiB, so that a larger one can be
# written later in its place.
SLOT    := build/kernel-slot.img
# The size of that place, in bytes, the same as KERNEL_SIZE in src/update.rs, and the size from
# which it is time to think about it. In memory there is a bit less room: see linker.ld.
KERNEL_MAX  := 1572864
KERNEL_WARN := 1331200
# Those of programs/src/bin, if somebody adds them: the project does not have any.
NAMES   := $(basename $(notdir $(wildcard programs/src/bin/*.rs)))
PROGRAMS := $(NAMES:%=build/programs/%.elf)
# On the card, they are in a directory of their own, where they are not started. Those chosen with
# EXAMPLES="web led" are also with the programs.
EXAMPLE_NAMES := $(basename $(notdir $(wildcard examples/src/bin/*.rs)))
ALL_EXAMPLES := $(EXAMPLE_NAMES:%=build/examples/%.elf)
# Next to each one, how it is made.
SOURCES  := $(EXAMPLE_NAMES:%=examples/src/bin/%.rs)
CHOSEN   := $(EXAMPLES:%=build/examples/%.elf)
SDCARD  := build/sdcard
# Configuration of the firmware: the usual one and the one that tries the other kernel.
CONFIGS := build/config.txt build/tryboot.txt
FW_URL  := https://github.com/raspberrypi/firmware/raw/stable/boot
FW      := $(addprefix build/firmware/,bootcode.bin start.elf fixup.dat)
# Firmware of the Wi-Fi chip, from a pinned version.
WIFI_URL := https://github.com/RPi-Distro/firmware-nonfree/raw/323b1ec66b69c7b8f0f5cfa47e282d085b2e129e/debian/added-firmware/brcm
# For the two chips that a Zero 2 W may have.
WIFI     := $(addprefix build/wifi/brcmfmac,43436-sdio.bin 43436-sdio.txt 43436-sdio.clm_blob \
	43436s-sdio.bin 43436s-sdio.txt)

HOST    := $(shell rustc -vV | sed -n 's/^host: //p')
LLVM    := $(shell rustc --print sysroot)/lib/rustlib/$(HOST)/bin

# Card for QEMU: a 63 MiB FAT32 partition with the same content as build/sdcard,
# except for the firmware and the settings.
SDIMG   := build/sd.img

# The key that signs the updates and the requests for the log. The board has the same one in settings.txt.
KEY     := update.key

# The board to talk to, by name or address. For another one: make logs BOARD=192.168.1.50
BOARD   ?= zeroos.local

.PHONY: all size qemu test sdcard update settings programs files watch logs restart key objdump timezones authorities clean FORCE

all: $(IMG) $(PROGRAMS) $(ALL_EXAMPLES) size

# Cargo already knows what needs rebuilding; that is why it always runs.
$(ELF) $(NAMES:%=$(TARGET)/%) $(EXAMPLE_NAMES:%=$(TARGET)/%) &: FORCE
	cargo build --release --workspace

$(IMG): $(ELF)
	@mkdir -p $(@D)
	$(LLVM)/llvm-objcopy --strip-all -O binary $< $@

# Shows how much of its place on the card the kernel takes up. A larger one goes no further.
size: $(IMG)
	@size=$$(stat -c %s $<); \
	echo "the kernel takes up $$(((size + 1023) / 1024)) KiB of $$(($(KERNEL_MAX) / 1024))"; \
	if [ $$size -gt $(KERNEL_MAX) ]; then \
		echo "error: the kernel does not fit in its place on the card" >&2; exit 1; \
	elif [ $$size -ge $(KERNEL_WARN) ]; then \
		echo "warning: only $$((($(KERNEL_MAX) - size) / 1024)) KiB are left for the kernel" >&2; \
	fi

$(SLOT): $(IMG) | size
	cp $< $@
	truncate -s $(KERNEL_MAX) $@

# The programs that the kernel runs, without the debug information.
build/programs/%.elf: $(TARGET)/%
	@mkdir -p $(@D)
	$(LLVM)/llvm-objcopy --strip-all $< $@

build/examples/%.elf: $(TARGET)/%
	@mkdir -p $(@D)
	$(LLVM)/llvm-objcopy --strip-all $< $@

build/config.txt: sd/config.txt
	@mkdir -p $(@D)
	cp $< $@

build/tryboot.txt: sd/config.txt
	@mkdir -p $(@D)
	sed 's|^kernel=.*|kernel=system/kernel-b.img\ncmdline=system/trial.txt|' $< > $@

# The HDMI screen shows up in a window and the UART in the terminal. Without a desktop:
# make qemu QEMU_DISPLAY=none
QEMU_DISPLAY ?= gtk

# raspi3ap is the closest QEMU machine: same SoC and 512 MiB of RAM. When the kernel restarts
# the board, QEMU ends: otherwise, it would look as if it had just been plugged in. Its
# watchdog does not wait (see src/restart.rs).
qemu: $(IMG) $(SDIMG)
	qemu-system-aarch64 -M raspi3ap -no-reboot -kernel $< -append zeroos.nowatchdog -drive file=$(SDIMG),if=sd,format=raw -display $(QEMU_DISPLAY) -serial mon:stdio

# Tests on the computer: first the parts of the kernel that can run on it (tests/unit), then the
# library of the programs (tests/library.rs), the program for the computer, with made-up boards, and
# the whole kernel in the emulator, in some of them with a made-up network. Only some of them:
# make test ONLY=card
test: $(IMG) $(SDIMG) build/zboard
	rustc --edition 2024 --test -O -C debug-assertions=on -C overflow-checks=on -o build/test-unit tests/unit/main.rs
	rustc --edition 2024 -O -o build/test-emulator tests/emulator.rs
	rustc --edition 2024 --test -O -C debug-assertions=on -C overflow-checks=on -o build/test-library tests/library.rs
	rustc --edition 2024 --test -O -o build/test-board tests/board.rs
	build/test-unit $(ONLY)
	build/test-library $(ONLY)
	build/test-board $(ONLY)
	build/test-emulator $(ONLY)

# Changes only when others are chosen, so that the card is made again.
build/chosen.txt: FORCE
	@mkdir -p $(@D)
	@echo "$(EXAMPLES)" | cmp -s - $@ || echo "$(EXAMPLES)" > $@

$(SDIMG): $(SLOT) $(CONFIGS) sd/trial.txt $(PROGRAMS) $(ALL_EXAMPLES) $(SOURCES) $(CHOSEN) build/chosen.txt
	rm -f $@
	truncate -s 64M $@
	echo 'start=2048, type=c' | sfdisk -q $@
	mkfs.fat -F 32 --offset 2048 $@ 64512 > /dev/null
	mmd -i $@@@1M ::/programs ::/examples ::/examples/src ::/system
	mcopy -i $@@@1M $(CONFIGS) ::/
	mcopy -i $@@@1M $(SLOT) ::/system/kernel-a.img
	mcopy -i $@@@1M $(SLOT) ::/system/kernel-b.img
	mcopy -i $@@@1M sd/trial.txt ::/system/
	$(if $(PROGRAMS)$(CHOSEN),mcopy -i $@@@1M $(PROGRAMS) $(CHOSEN) ::/programs/)
	mcopy -i $@@@1M $(ALL_EXAMPLES) ::/examples/
	mcopy -i $@@@1M $(SOURCES) ::/examples/src/

# Leaves in build/sdcard everything that has to be copied to the microSD card.
sdcard: $(SLOT) $(CONFIGS) $(PROGRAMS) $(ALL_EXAMPLES) $(CHOSEN) $(FW) $(WIFI)
	@mkdir -p $(SDCARD)/programs $(SDCARD)/examples/src $(SDCARD)/system/wifi
	cp $(FW) $(CONFIGS) $(SDCARD)/
	$(if $(PROGRAMS)$(CHOSEN),cp $(PROGRAMS) $(CHOSEN) $(SDCARD)/programs/)
	cp $(ALL_EXAMPLES) $(SDCARD)/examples/
	cp $(SOURCES) $(SDCARD)/examples/src/
	cp $(SLOT) $(SDCARD)/system/kernel-a.img
	cp $(SLOT) $(SDCARD)/system/kernel-b.img
	cp sd/trial.txt sd/settings-example.txt $(SDCARD)/system/
	cp $(WIFI) $(SDCARD)/system/wifi/
	@ls -l $(SDCARD) $(SDCARD)/programs $(SDCARD)/examples $(SDCARD)/system $(SDCARD)/system/wifi

build/firmware/%:
	@mkdir -p $(@D)
	curl -fL --no-progress-meter -o $@.tmp $(FW_URL)/$*
	mv $@.tmp $@

build/wifi/%:
	@mkdir -p $(@D)
	curl -fL --no-progress-meter -o $@.tmp $(WIFI_URL)/$*
	mv $@.tmp $@

update_FILES   = $(IMG) $(PROGRAMS) $(CHOSEN) examples $(ALL_EXAMPLES) $(SOURCES)
settings_FILES = $(SDCARD)/settings.txt
logs_FILES     = build/logs
# Make has a GET of its own, from another time.
ifeq ($(origin GET),default)
GET :=
endif
files_FILES    = build/files $(if $(GET),get $(GET))$(if $(SEND),send $(SEND))$(if $(REMOVE),remove $(REMOVE))
programs_FILES = $(if $(START),start $(START))$(if $(STOP),stop $(STOP))$(if $(RESTART),restart $(RESTART))$(if $(REMOVE),remove $(REMOVE))

# Sends the kernel, the programs and the examples to a board through the network: make update
update: size $(IMG) $(PROGRAMS) $(ALL_EXAMPLES) $(CHOSEN)
# Sends the settings that are in build/sdcard: make settings
# Brings the log of a board to build/logs: make logs
# Shows how the programs of a board are: make programs. It also starts them or
# stops them, adding START=hello, STOP=hello or RESTART=hello. REMOVE="hello web" removes them from the card.
# Lists what the programs of a board have saved: make files. With GET=hello or
# GET=hello/state.txt, it brings it to build/files/hello. SEND=hello/state.txt sends it from there,
# and REMOVE=hello/state.txt removes it from the board.
# Shows the messages of a board as they come out, until Ctrl+C: make watch
# Restarts a board: make restart
update settings programs files watch logs restart: build/zboard
	@test -f $(KEY) || { echo "there is no key: create it with \"make key\""; exit 1; }
	@build/zboard $@ --board $(BOARD) --key $(KEY) $($@_FILES)

build/zboard: tools/zboard.rs $(wildcard tools/template/*) src/settings/lines.rs src/update.rs src/crypto.rs
	@mkdir -p $(@D)
	rustc --edition 2024 -O -o $@ $<

# Creates the key, if there is none, and shows the line that goes in settings.txt.
key:
	@test -f $(KEY) || (umask 077; od -An -N16 -tx1 /dev/urandom | tr -d ' ' > $(KEY))
	@echo "Add this line to settings.txt on the microSD card:"
	@echo "update.key=$$(cat $(KEY))"

objdump: $(ELF)
	$(LLVM)/llvm-objdump -d --demangle $<

clean:
	cargo clean
	rm -rf build

# Updates src/timezones.txt with the rules of this computer: the last line of each file is
# the rule for the future.
ZONEINFO := /usr/share/zoneinfo
timezones:
	@{ echo "# Time zones, from tzdata $$(sed -n '1s/.* //p' $(ZONEINFO)/tzdata.zi). Made by \"make timezones\"."; \
	awk '$$1 == "Z" { print $$2 } $$1 == "L" { print $$3 }' $(ZONEINFO)/tzdata.zi \
	| LC_ALL=C sort \
	| while read -r zone; do echo "$$(tail -n 1 $(ZONEINFO)/$$zone) $$zone"; done \
	| awk '{ names[$$1] = names[$$1] " " $$2 } END { for (rule in names) print rule names[rule] }' \
	| LC_ALL=C sort; } > src/timezones.txt

# Updates the authorities that the programs trust to check servers, with those of this computer, which
# its system keeps up to date. If somebody has added others to it, they come too: look at what changes.
CERTIFICATES := $(firstword $(wildcard /etc/pki/tls/certs/ca-bundle.crt /etc/ssl/certs/ca-certificates.crt /etc/ssl/cert.pem))
authorities:
	@mkdir -p build
	rustc --edition 2024 -O -o build/authorities tools/authorities.rs
	build/authorities $(CERTIFICATES) > build/authorities.txt
	cp build/authorities.txt programs/src/tls/authorities.txt
