# ZeroOS

**English** · [Català](README.ca.md) · [Español](README.es.md)

A small operating system for the Raspberry Pi Zero 2 W, written from scratch in Rust, without Linux
and without any external library. The board starts in a few seconds, connects to the Wi-Fi, runs the
programs on its microSD card, and is managed from a browser or from the computer, without a screen or
a keyboard.

## What it can do

- **Programs.** It runs those on the card at once, on the four cores, each one in its own memory: one
  that fails does not affect the others, and is started again. They are written in Rust, with a
  library for files, databases, network, HTTPS, web pages, pins, I2C, SPI, and date and time, and there is a short example of
  each thing. They can also be written in Go, with [zeroos-go](https://github.com/jncss/zeroos-go),
  and in Lua, with [zeroos-lua](https://github.com/jncss/zeroos-lua).
- **Services.** Ready-made programs for the other devices at home, such as an MQTT server or a network folder, are in a project
  of their own, [zeroos-services](https://github.com/jncss/zeroos-services): only those that you want go on the board.
- **Administration page.** The state of the board, programs, files, Wi-Fi, settings, updates and
  logs, from any browser, with a user and a password.
- **Schedule.** It starts and stops programs, or restarts itself, at the times that you choose, like the
  cron of Linux but without having to know how to write it.
- **Updates over the network.** The kernel, the programs and the settings are changed without taking
  out the card. A new kernel, or new settings, are tried out first: if the board does not come back to
  the network with them, it returns to the previous ones by itself.
- **Network.** 2.4 GHz Wi-Fi with WPA2, a second network for when the first one fails, automatic or
  fixed address, a name such as `zeroos.local`, and time from the internet. Programs can connect to
  servers and be servers.
- **It looks after itself.** It keeps a log on the card, restarts after a fatal error or if it hangs,
  and is written so that a power cut does not leave files halfway.
- **Screen.** The messages come out through HDMI, in colours, and through the serial port, but neither is needed.

What it does not have: USB, Bluetooth, sound, or graphics for the programs. It only works on the
Zero 2 W, and its page is not encrypted: it is meant for a network that you trust.

## Getting started

You need a Raspberry Pi Zero 2 W, a microSD card, a 2.4 GHz Wi-Fi network with WPA2, and a Linux
computer with `make`, `curl` and `rustup`, which installs everything else by itself.

1. Create the key for the updates, and build everything. This also downloads the firmware of the
   board and of the Wi-Fi chip:

       make key
       make sdcard

2. Create the settings, `build/sdcard/settings.txt`, from the example:

       cp sd/settings-example.txt build/sdcard/settings.txt

   Fill in at least these, removing the `#` from the last three. The line with `update.key` is the one
   shown by `make key`:

       wifi.country=ES
       wifi.ssid=your-network
       wifi.password=your-password
       update.key=...
       admin.user=admin
       admin.password=...

3. Format the first partition of the card (MBR table) as FAT32, and copy the **content** of
   `build/sdcard/` to its root.
4. Put the card in the board and plug it in. The green LED stays lit, and in about 10 seconds the board
   is on the network.
5. Open `http://zeroos.local:88/` in a browser and sign in. If your computer does not find the name,
   use the address of the board: it comes out on the screen, if there is one, and in the router's list
   of devices, as `zeroos`. See [Name and address](docs/en/network.md#name-and-address).

If the board does not get to the network, its messages tell why: on the screen or, without one, through the
[serial port](docs/en/log.md#serial-console-optional).

From here on, the card can stay in the board: programs, settings and new versions go through the
[administration page](docs/en/administration.md) or [from the computer](docs/en/computer.md).

The card is laid out like this:

    bootcode.bin, start.elf, fixup.dat, config.txt   required here by the board
    tryboot.txt                                      to try out another kernel
    settings.txt                                     your settings
    crontab.txt                                      what is done at certain times, if there is something
    computers.txt                                    those that the page can turn on, if there is any
    programs/                                        your programs
    examples/                                        programs that are not started, and their sources in src
    data/                                            what the programs save
    shared/                                          files for all the programs, and for the computers with a service
    tmp/                                             what they do not have to keep: it is emptied at each start
    system/                                          the kernel, its files and the logs

## Documentation

| Subject                                          | What is there                                                                           |
| ------------------------------------------------ | --------------------------------------------------------------------------------------- |
| [Programs](docs/en/programs.md)                  | Starting them, writing them, and what they can do: files, network, pins, I2C, SPI, time |
| [Databases](docs/en/databases.md)                | Keeping records in tables, and looking for them                                         |
| [Programs of your own](docs/en/projects.md)      | Making them with VSCode, without this project, and for several boards                   |
| [Administration page](docs/en/administration.md) | The web page, section by section, and how it is protected                               |
| [Schedule](docs/en/schedule.md)                  | What the board does by itself at certain times                                          |
| [From the computer](docs/en/computer.md)         | Everything that can be done with `make`: updates, programs, files, settings, logs       |
| [Log](docs/en/log.md)                            | The messages, what is saved on the card, and the serial port                            |
| [All the settings](docs/en/settings.md)          | What can be written in `settings.txt`                                                   |
| [Network](docs/en/network.md)                    | Wi-Fi, name, address, time, and what programs can do with them                          |
| [Building and testing](docs/en/building.md)      | The `make` commands, the emulator and the tests                                         |
| [Inside the kernel](docs/en/kernel.md)           | How it works inside, and what each source file does                                     |

## License

ZeroOS is under the [MIT license](LICENSE): anybody can use it, change it and share it, also in commercial products,
as long as the copyright notice and the license stay with it. It comes without any warranty.

These parts are made by others, and have their own licenses:

- The font of the screen is [Spleen](https://github.com/fcambus/spleen) 8x16 2.3.0, by Frederic
  Cambus, under the 2-clause BSD license (see `font/LICENSE`).
- The firmware of the board and that of the Wi-Fi chip, which `make sdcard` downloads, belong to
  Raspberry Pi and Broadcom. They are not part of this project.
