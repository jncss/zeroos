# Log

[ZeroOS](../../README.md) · **English** · [Català](../ca/log.md) · [Español](../es/log.md)

The messages of the kernel and of the programs are all alike: when, how serious they are, who writes them and what
they say.

    2026-12-31
    23:43:30.118        hello    waiting for the network
    23:43:33.268        wifi     connected (channel 7, -29 dBm)
    23:43:36.395        hello  | Hello, world!
    23:43:36.395        hello    ended with code 0
    23:43:37.030        start    ready in 7.0 s: http://zeroos.local:88/
    23:43:40.191 ERROR  blink    not found

What a program writes has a `|`. There are four levels:

| Level     | What it is                                                            | On the screen |
|-----------|-----------------------------------------------------------------------|---------------|
| `detail`  | Only useful to look for a problem, such as the version of the firmware | It is not there |
| (nothing) | What usually happens                                                  | Grey          |
| `WARN`    | Something is not as it should be, but the board goes on               | Yellow        |
| `ERROR`   | Something could not be done. `FATAL`, if it stops the kernel          | Red           |

The screen shows the seconds since the start instead of the time. When the board can be used, it says `ready`, with
the address of the page and how many errors and warnings there have been: in green if there are none and in yellow
if there are. After 30 seconds without network, it says so.

The messages are also saved on the microSD card, in `system/logs`, so that what happened before unplugging the
board is not lost. The board does not know the time until it arrives from the internet, a few seconds after the
start: it is then added to the earlier messages too. Without internet, there are only the seconds since the start.
On the [administration page](administration.md), "Console" shows them as they come out and "Logs", those of
each start. They can also be brought to the computer with
the same key as the updates:

    make logs

It leaves them in `build/logs/`, one file for each start of the board. The last one is that
of the current start. If the board does not connect to the network, the files can also be
read by putting the card in the computer.

There are 16 files of up to 64 KiB: when they are all used, the oldest one is written over.
What is new is saved once per second, so unplugging the board loses the last second at most.

If an error stops the kernel (`***`), its message is also saved, in `system/logs/error.bin`.
The next start adds it to the end of the log of the start that failed, and says so in its
own. The file is reserved when the board starts, and written without using the file system,
which might be what failed. Errors from before the log starts, about one second after the
board does, can only be seen on the screen.

Once the error is saved, the board restarts by itself after 10 seconds, which leaves time to
read the screen. After 3 errors in a row it stays stopped, until it is unplugged and plugged
in again. An error after working for 10 minutes or more does not count as in a row. If the
error is from before the log starts, the board does not restart either, as it could not count
them.

If the kernel hangs, it is an error too. A core that does not attend to its timer for 5
seconds stops the kernel, and the message tells where it was (`ELR`). If none of the cores can
do even that, the watchdog of the chip restarts the board after 15 seconds: the log then only
says that the kernel could not save why. A program that never ends does not hang the kernel.

The log has no passwords or keys, but it does have the name of your Wi-Fi network, and if it
is not found, those of the networks nearby. That is why the key is needed to read it.

## Serial console (optional)

The messages also go out through the UART at 115200 baud, in the format of the [log](log.md). You need a **3.3 V** USB-serial
adapter (5 V may damage the board):

| Adapter | Raspberry Pi     |
|---------|------------------|
| GND     | pin 6 (GND)      |
| RX      | pin 8 (GPIO 14)  |
| TX      | pin 10 (GPIO 15) |

To open it, for example: `picocom -b 115200 /dev/ttyUSB0`.

If the board does not get to the network and there is no screen, this tells why. With `serial.colors=yes` in the
settings, the messages have colours, which not all the terminals can show.
