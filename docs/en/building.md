# Building and testing

[ZeroOS](../../README.md) · **English** · [Català](../ca/building.md) · [Español](../es/building.md)

| Command          | What it does                                                               |
| ---------------- | -------------------------------------------------------------------------- |
| `make`           | Builds the kernel, `build/kernel8.img`, the programs and the examples      |
| `make sdcard`    | Leaves in `build/sdcard` everything that goes on the card                  |
| `make qemu`      | Runs it in the QEMU emulator (to quit: Ctrl-A and then X)                  |
| `make test`      | Tests the kernel on the computer and in the emulator                       |
| `make key`       | Creates the key for the updates, or shows it                               |
| `make update`    | Sends the kernel, the programs and the examples to the board               |
| `make settings`  | Sends the settings                                                         |
| `make programs`  | Shows the programs of the board, and starts, stops or removes them         |
| `make files`     | Shows what the programs have saved, and brings, sends or removes it        |
| `make watch`     | Shows the messages of the board as they come out, in colours               |
| `make logs`      | Brings the logs                                                            |
| `make restart`   | Restarts the board                                                         |
| `make objdump`   | Disassembles the kernel                                                    |
| `make authorities` | Updates the authorities that the programs trust for `https`             |
| `make timezones` | Updates the rules of the time zones                                        |
| `make clean`     | Removes everything built, including `build/sdcard` with your settings      |

`make` also shows how much the kernel takes up of the 1.5 MiB that it has on the card. From 1300 KiB on it
warns, and a kernel that does not fit is neither sent nor put on a card.

The kernel carries the administration page compressed, which needs `gzip` to build it.

`make qemu` creates a test card, `build/sd.img`, and for that it needs `sfdisk`, `mkfs.fat`
(dosfstools package) and `mcopy` (mtools package). Without a desktop, add `QEMU_DISPLAY=none`. The
emulator does not have the Wi-Fi chip, and shows `the chip does not answer`: there is no network
there.

`make test` needs the same, and takes about a minute. First it tests on the computer the
parts of the kernel that can run there: dates, schedule, settings, encryption, updates, the card
(also with power cuts and damaged cards) and the network, with two boards joined by a cable that
loses data. Then it tests what the programs use to connect to others (MQTT, web and encrypted
connections), with made-up servers and connections recorded with OpenSSL, and the program for the
computer, with made-up boards.

Last, it starts the whole kernel in the emulator: with programs that fail, with one made outside the
project, with wrong settings and without a card. In some of these tests the kernel has a network,
through a made-up cable and router instead of the Wi-Fi: programs that connect to others or wait for
visits, `zboard` changing programs, files, settings and the kernel, and the administration page in a
browser. They also unplug the board while it tries something out. The browser has to be Chrome or
Chromium; without it, that test is skipped. None of this needs the real network, nor touches any
real board.

To run only some of the tests: `make test ONLY=card`. The Wi-Fi itself can only be tested on a
board.
