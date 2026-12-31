# Suggestions for ZeroOS

What could be improved, from a review of the code, the limits, the documentation and the repository
on 1 January 2027. The base is good: no external crates, no warnings of its own, and a board that
stands power cuts, hangs and bad updates.

## In short

| #  | Suggestion                                              | What for                    | Size   |
| -- | ------------------------------------------------------- | --------------------------- | ------ |
| 1  | [A copy of the project elsewhere](#1-a-copy-of-the-project-elsewhere) | Not losing it | Small  |
| 2  | [Automatic tests](#2-automatic-tests) (started)         | Changing things without fear | Medium |
| 3  | [A second Wi-Fi network](#3-a-second-wi-fi-network)     | Not losing the board        | Small  |
| 4  | [Backup from the page](#4-backup-from-the-page)         | Recovering a card           | Small  |
| 5  | [MQTT](#5-mqtt)                                         | Home automation             | Medium |
| 6  | [PWM and SPI](#6-pwm-and-spi)                           | More devices                | Medium |
| 7  | [HTTPS for the programs](#7-https-for-the-programs)     | Services on the internet    | Large  |
| 8  | [Permissions for each program](#8-permissions-for-each-program) | Security            | Medium |
| 9  | [Version of the system calls](#9-version-of-the-system-calls) | Clear errors          | Small  |
| 10 | [A shorter README](#10-a-shorter-readme)                | Finding things              | Medium |
| 11 | [Splitting `app.js`](#11-splitting-appjs)               | Maintenance                 | Small  |
| 12 | [Watching the size of the kernel](#12-watching-the-size-of-the-kernel) | Room to grow | Small  |

They are in the order in which I would do them. The first two protect everything else. The next two
are short, and useful from the first day. HTTPS is the one that opens the most doors, but also the
longest.

## Protecting the work

### 1. A copy of the project elsewhere

The repository is only on one computer: if its disk fails, everything is lost. A private repository
or a copy on another disk is enough.

Git leaves out `settings.txt`, `wifi.txt` and `update.key` on purpose, because they have passwords
and keys. They have to be kept apart, somewhere safe, and never in the repository.

### 2. Automatic tests

Started: `make test` checks, on the computer, the parts of the kernel that only calculate (dates,
schedule, settings, encryption, network, card) and starts the whole kernel in the emulator.

What is left is what needs a network: the emulator does not have the Wi-Fi chip. It would take a
simulated network and a browser to check the administration page, the updates and the programs that
act as servers.

## Using it every day

### 3. A second Wi-Fi network

Only one fits in the settings. If the router is changed, or its password, the board is out of reach
and the card has to be taken out. With a second network, used when the first one fails, it would
still be there.

### 4. Backup from the page

A button to download the settings, the schedule, the programs and what they have saved, in a single
file, and another one to put it all back. Cards wear out: with this, a new one would be ready in
minutes. The file would have the passwords inside, and the page should say so.

### 5. MQTT

The usual way of sending measurements to Home Assistant and similar systems, inside the home
network. It is a simple protocol over TCP, which the programs already have: it could be a module of
the library of the programs, with an example, without touching the kernel. Without encryption, it is
only for a trusted network.

### 6. PWM and SPI

Programs have pins and I2C. With PWM they could also dim a LED or move a servo, and with SPI, use
many small screens and faster sensors.

### 7. HTTPS for the programs

The greatest limitation: almost no service on the internet accepts connections without encryption.

It needs a key exchange, encryption with authentication, and checking certificates against a list
of trusted authorities. Of all that, the kernel only has the hash functions and the clock. I would
put it in the library of the programs, not in the kernel: a fault would only affect one program, and
the kernel would not grow.

## Security

### 8. Permissions for each program

Any program can use the network and the pins, and read almost the whole card, except the settings
and `system`. The section "Programs" of the page could have a choice for each one: network, pins, files
of others. It matters more the day programs written by others are run.

### 9. Version of the system calls

If the system calls change, an old program with a new kernel can fail without explaining why. Each
program could carry the version it was built for, and the kernel would say "it was built for another
version" instead of starting it.

## Maintenance

### 10. A shorter README

It has more than 940 lines, in three languages. The introduction and the first steps could stay
there, and the rest go to a `docs/` directory, with one file per subject.

### 11. Splitting `app.js`

The code of the administration page has 1,901 lines in one file. One file per section would be
easier to follow.

### 12. Watching the size of the kernel

It takes up 746 KiB of the 1 MiB reserved for it on the card. There is room, but it should be known
before it runs out: `make` could show the size, and warn from 900 KiB on.

## Not checked on a real board yet

These work in the emulator, or have only been checked in part:

- A fatal error, and the change of day, with the new format of the messages.
- Copying large files from the page.
- Renaming or moving a program that is started with the board.
- "Full screen" in the console of the page.
- A Zero 2 W with the 43436S Wi-Fi chip.
