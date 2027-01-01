# Inside the kernel

[ZeroOS](../../README.md) · **English** · [Català](../ca/kernel.md) · [Español](../es/kernel.md)

The kernel starts on the bare hardware, with no other system below, and does not use any external crate.

## Source files

**Start**

| File               | What it does                                                 |
| ------------------ | ------------------------------------------------------------ |
| `src/boot.s`       | Entry of all cores, EL2→EL1, stack, .bss, vectors            |
| `src/main.rs`      | `kernel_main`, the tasks, exceptions and panics              |
| `src/smp.rs`       | Starting and stopping cores 1-3                              |
| `linker.ld`        | Memory map (kernel at 0x80000)                               |

**Memory and tasks**

| File               | What it does                                                 |
| ------------------ | ------------------------------------------------------------ |
| `src/mmu.rs`       | Page tables, permissions and caches                          |
| `src/heap.rs`      | Dynamic memory                                               |
| `src/sched.rs`     | Task scheduler                                               |
| `src/lock.rs`      | Mutual exclusion between cores and between tasks             |
| `src/irq.rs`       | Interrupt controllers and dispatching                        |
| `src/timer.rs`     | Periodic interrupt, waits and uptime                         |

**Programs**

| File               | What it does                                                 |
| ------------------ | ------------------------------------------------------------ |
| `src/process.rs`   | Running programs and system calls                            |
| `src/programs.rs`  | Starting and stopping the programs                           |
| `src/origins.rs`   | Where the programs were before, to move them back            |
| `src/space.rs`     | Memory seen by each program                                  |
| `src/elf.rs`       | Reading ELF executables                                      |
| `src/data.rs`      | What programs can do with the card                           |
| `programs/`        | The library of the programs                                  |
| `examples/`        | Example programs                                             |
| `tests/`           | Tests of the kernel: "make test"                             |

**microSD card**

| File               | What it does                                                 |
| ------------------ | ------------------------------------------------------------ |
| `src/sd.rs`        | Reading and writing blocks of the microSD card               |
| `src/sdhost.rs`    | microSD card controller                                      |
| `src/fat.rs`       | Reading and replacing FAT32 files                            |
| `src/fat/write.rs` | Creating, resizing and removing FAT32 files                  |
| `src/fat/edit.rs`  | FAT32 files changed in place, by several at once             |
| `src/file.rs`      | Files for the databases, whose engine is that of the programs |

**Network**

| File               | What it does                                                 |
| ------------------ | ------------------------------------------------------------ |
| `src/chip.rs`      | Identifying and booting the Wi-Fi chip                       |
| `src/emmc.rs`      | Wi-Fi chip controller                                        |
| `src/sdio.rs`      | Communication with SDIO devices                              |
| `src/wifi.rs`      | Commands to the firmware of the Wi-Fi chip                   |
| `src/scan.rs`      | Parsing the Wi-Fi networks found                             |
| `src/wpa.rs`       | Key negotiation with the Wi-Fi network (WPA2)                |
| `src/link.rs`      | State of the Wi-Fi connection and scans                      |
| `src/cable.rs`     | Network cable of the emulator, for the tests                 |
| `src/net.rs`       | Network: ARP, IPv4 and ping replies                          |
| `src/dhcp.rs`      | Requesting and renewing the IP address                       |
| `src/mdns.rs`      | Name of the board on the local network, `zeroos.local`       |
| `src/dns.rs`       | Looking up the address of an internet name                   |
| `src/probe.rs`     | Pings to others, and who there is on the local network       |
| `src/services.rs`  | What the devices of the network offer                        |
| `src/tcp.rs`       | TCP connections                                              |
| `src/socket.rs`    | Network connections of the programs                          |
| `src/wake.rs`      | Turning on the computers of the local network                |
| `src/crypto.rs`    | SHA-1, SHA-256, HMAC, PBKDF2 and AES                         |
| `src/random.rs`    | Random number generator of the chip                          |

**Settings and time**

| File               | What it does                                                 |
| ------------------ | ------------------------------------------------------------ |
| `src/settings.rs`  | Reading `settings.txt`                                       |
| `src/settings/`    | The lines of `settings.txt`, also for the computer           |
| `src/clock.rs`     | Date and time                                                |
| `src/ntp.rs`       | Asking an internet server for the time                       |
| `src/zone.rs`      | Time zones and daylight saving                               |
| `src/cron.rs`      | What is done at certain times                                |
| `src/cron/`        | When it is due, as in `crontab.txt`                          |
| `src/timezones.txt` | Rules of the time zones                                      |

**Management**

| File               | What it does                                                 |
| ------------------ | ------------------------------------------------------------ |
| `src/admin.rs`     | Port to manage the board: the page and the computer          |
| `src/admin/`       | What the page and the computer can ask for, and its files    |
| `src/admin/app/`   | Code of the page, one file for each section                  |
| `src/update.rs`    | Signature and encryption of the updates                      |
| `src/trial.rs`     | Trying out another kernel or other settings                  |
| `tools/zboard.rs`  | For the computer: updates, settings, programs, files and log |
| `tools/authorities.rs` | Makes the list of authorities that the programs trust     |
| `tools/template/`  | Files of a new program, for `zboard new`                     |

**Messages and errors**

| File               | What it does                                                 |
| ------------------ | ------------------------------------------------------------ |
| `src/console.rs`   | Messages with their level, to the screen, the UART and the log |
| `src/log.rs`       | Log on the microSD card, in several files                    |
| `src/screen.rs`    | Text screen over HDMI                                        |
| `src/uart.rs`      | PL011 serial port                                            |
| `src/fatal.rs`     | Saving the errors that stop the kernel, and restarting       |
| `src/hang.rs`      | Noticing that the kernel has hung                            |
| `src/restart.rs`   | Restarting the board, and its watchdog                       |

**Pins and chip**

| File               | What it does                                                 |
| ------------------ | ------------------------------------------------------------ |
| `src/gpio.rs`      | Pins and LED                                                 |
| `src/pins.rs`      | Pins of the connector for the programs                       |
| `src/i2c.rs`       | I2C devices for the programs                                 |
| `src/spi.rs`       | SPI devices for the programs                                 |
| `src/pwm.rs`       | Pins that go up and down by themselves (PWM)                 |
| `src/mailbox.rs`   | Requests to the GPU firmware                                 |
| `src/mmio.rs`      | Access to the registers of the chip                          |
| `sd/config.txt`    | Firmware configuration                                       |

The MMU uses an identity map: code is execute-only, constants are read-only and data is not
executable. Address 0 and the page below the stack are not mapped, so null pointers and
stack overflows raise an exception.

A fatal kernel error on any core stops the others and, after 10 seconds, restarts the board
(see [Log](log.md)). An error in a program only stops that program.

## Tasks

    let name = String::from("world");
    let created = sched::spawn("greeting", move || {
        for _ in 0..3 {
            println!("hello, {name}");
            sched::sleep_ms(100);
        }
    });

A task ends when its function returns, and its memory is then freed. There is no fixed limit:
each one takes 64 KiB of stack, and `spawn` returns `false` if there is not enough memory.
They are spread over the four cores, and the timer preempts them every 10 ms if they do not
yield earlier with `sched::sleep_ms` or `sched::yield_now`.

Since a task can be interrupted and go on on another core at any time, shared data must be
protected:

- With atomics or `Lock`, if the operation is short. Inside `Lock::with` it is not possible
  to sleep or yield.
- With `Mutex`, if it is long. Whoever waits sleeps, and it only works from tasks.

## Dynamic memory

`Box`, `Vec`, `String`, `format!` and the rest of the `alloc` crate work from any task and
core:

    use alloc::{format, vec::Vec};

It uses all the free RAM after the first 2 MiB. Each request takes up a power of two, from 32
bytes to 128 MiB: asking for 5 KiB uses 8. If there is not enough memory, the kernel stops with
an error; `Vec::try_reserve` avoids it.

Memory shared with the GPU or DMA (which do not see the ARM caches) will have to be cleaned
or invalidated explicitly.

## Files on the microSD card

    for entry in fat::list("/")? {
        println!("{} ({} bytes)", entry.name, entry.size);
    }
    let data: Vec<u8> = fat::read("/directory/file.txt")?;

It uses the first FAT32 partition, supports long names and is not case-sensitive.
`fat::mount` must be called first, and all of it only works from tasks. `read` loads the
whole file into memory; to read it in chunks there is `fat::open`.

There are several ways to write. `fat::replace` replaces the content of a file with another
one of exactly the same size, without touching the structure of the file system.
`fat::write` creates a file, or replaces it with another one of any size: the new content is
written in free space and only then takes the place of the old one, so if the power is cut
there is always a whole file, either the old one or the new one. `fat::append` makes a file
longer, `fat::remove` removes it and `fat::create_directory` creates a directory. All of them
check what they write. A file that is open cannot be read any more once it is replaced or
removed.

Programs can only write in their own directory, inside `data`, and they cannot read everything:
as they can use the network, the kernel does not let them open what other programs have saved, nor
anything that could give away the password of the Wi-Fi network or the key of the updates. That is
the `system` directory, files and directories whose name starts with a
dot (such as the trash that some computers leave on the card), and the files called
`settings.txt` or `wifi.txt`, in any directory. If you keep a copy of the settings on the card
with another name, programs can read it.
