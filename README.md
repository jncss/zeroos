# ZeroOS

**English** · [Català](README.ca.md) · [Español](README.es.md)

A small operating system for the Raspberry Pi Zero 2 W, written from scratch in Rust, without Linux
and without any external library. The board starts in a few seconds, connects to the Wi-Fi, runs the
programs on its microSD card, and is managed from a browser or from the computer, without a screen or
a keyboard.

## What it can do

- **Programs.** It runs those on the card at once, on the four cores, each one in its own memory: one
  that fails does not affect the others, and is started again. They are written in Rust, with a
  library for files, network, web pages, pins, I2C, and date and time, and there is a short example of
  each thing.
- **Administration page.** The state of the board, programs, files, Wi-Fi, settings, updates and
  logs, from any browser, with a user and a password.
- **Schedule.** It starts and stops programs, or restarts itself, at the times that you choose, like the
  cron of Linux but without having to know how to write it.
- **Updates over the network.** The kernel, the programs and the settings are changed without taking
  out the card. A new kernel, or new settings, are tried out first: if the board does not come back to
  the network with them, it returns to the previous ones by itself.
- **Network.** 2.4 GHz Wi-Fi with WPA2, automatic or fixed address, a name such as `zeroos.local`, and
  time from the internet. Programs can connect to servers and be servers.
- **It looks after itself.** It keeps a log on the card, restarts after a fatal error or if it hangs,
  and is written so that a power cut does not leave files halfway.
- **Screen.** The messages come out through HDMI, in colours, and through the serial port, but neither is needed.

What it does not have: USB, Bluetooth, sound, graphics for the programs, or encrypted connections
(HTTPS). It only works on the Zero 2 W, and is meant for a network that you trust.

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
   of devices, as `zeroos`. See [Name and address](#name-and-address).

From here on, the card can stay in the board: programs, settings and new versions go through the
[administration page](#administration-page) or [from the computer](#from-the-computer).

The card is laid out like this:

    bootcode.bin, start.elf, fixup.dat, config.txt   required here by the board
    tryboot.txt                                      to try out another kernel
    settings.txt                                     your settings
    crontab.txt                                      what is done at certain times, if there is something
    programs/                                        your programs
    examples/                                        programs that are not started, and their sources
    data/                                            what the programs save
    system/                                          the kernel, its files and the logs

### Serial console (optional)

The messages also go out through the UART at 115200 baud, in the format of the [log](#log). You need a **3.3 V** USB-serial
adapter (5 V may damage the board):

| Adapter | Raspberry Pi     |
|---------|------------------|
| GND     | pin 6 (GND)      |
| RX      | pin 8 (GPIO 14)  |
| TX      | pin 10 (GPIO 15) |

To open it, for example: `picocom -b 115200 /dev/ttyUSB0`.

If the board does not get to the network and there is no screen, this tells why. With `serial.colors=yes` in the
settings, the messages have colours, which not all the terminals can show.

## Programs

At boot, the kernel starts the programs in the `programs` directory of the microSD
card: the files ending in `.elf`. To choose them, add their names to `settings.txt`:

    programs.startup=hello,web

They start one after another, in this order, and then they all run at once. Without this line, all of
them start, as they are on the card; with nothing after the `=`, none. They run in user mode
(EL0): each one only sees its own memory, and the kernel stops it if it tries to do anything
else. If a program fails (the kernel stops it, or it ends with a code other than 0), the kernel
starts it again: after 1 second, then 2, then 4, and so on up to 5 minutes, or from 1 second
again if it had been running for a minute. The programs that are started by another program are
up to it.

Programs start a few seconds before there is network. Each one can also wait until the board has an
address, until it knows the date and time, or both, and then for some seconds more (up to 3600) since the
previous one has started. The order and all of this can be changed in "Programs", on the administration
page, or in the settings:

    programs.network=web,client
    programs.time=client
    programs.delay=web:5

While a program waits for the network or the time, those after it go ahead; while it waits for its
delay, they wait too. The time comes from the internet, just after the network: without it, a
program that waits for the time does not start, unless it is restarted by hand.

There is only one in `programs`: `hello`, the smallest one, which prints "Hello, world!". In
`examples` there is a short one for each thing that programs can do:

| Example     | What it shows                                                         |
|-------------|-----------------------------------------------------------------------|
| `time`      | The date and time, and measuring how long something takes             |
| `memory`    | Dynamic memory: lists and texts                                       |
| `storage`   | Saving files, and counting how many times it has been started         |
| `processes` | Starting other programs and waiting for their results                 |
| `client`    | Connecting to an internet server, `example.com`                       |
| `server`    | Receiving connections, on port 8081                                   |
| `web`       | A web page with a button, on port 8080                                |
| `blink`     | The green LED of the board: makes it blink                            |
| `led`       | Outputs: makes a LED blink, on GPIO 17                                |
| `button`    | Inputs: tells when a button is pressed, on GPIO 27                    |
| `i2c`       | I2C: looks for the devices that are connected                         |

On the card, the examples are in the `examples` directory, where they are not started. Next to each one
there is its source, such as `web.rs`, which can be read in "Files" on the
[administration page](#administration-page). To use an example, move its `.elf` file to `programs` from
there. `make` also leaves them in `build/examples`, and can put them with the programs, on the card or on a board:

    make sdcard EXAMPLES="web led"
    make update EXAMPLES=web

To make a new one, copy `hello.rs`, or an example, to `programs/src/bin` with a name of its own:

    #![no_std]
    #![no_main]

    use programs::println;

    programs::program!(main);

    fn main() {
        println!("Hello, world!");
    }

`make sdcard` builds it and leaves it in `build/sdcard/programs`. To keep the editor from
showing false errors, also add it to `programs/Cargo.toml`, like `hello`.

`main` can also return an error. It is then printed, and the program ends with code 1:

    use programs::{Error, file};

    fn main() -> Result<(), Error> {
        file::write("state.txt", "on")?;
        Ok(())
    }

The library, `programs`, offers:

    extern crate alloc; // to use Vec, String, format!...
    use programs::{file, process};

    let data = file::read("/config.txt")?;          // the whole file
    let mut file = file::File::open("/large.bin")?; // or in chunks
    let count = file.read(&mut buffer)?;
    for entry in file::list("/programs")? { /* name, size, is_directory */ }

    let child = process::start("/programs/hello.elf", "arguments")?;
    let result = child.wait()?;                     // Exit::Code(0) if it went well
    let text = process::arguments();                // in the other program

Each program can also save files, in its own directory of the card:

    file::write("state.txt", "on")?;                // the whole file, up to 1 MiB
    file::append("measures.txt", "21.5\n")?;        // at the end, or creates it
    let state = file::read("state.txt")?;
    file::remove("state.txt")?;
    for entry in file::list("")? { /* what it has saved */ }

The paths that do not start with `/` are in that directory, which is `/data/hello` for `hello`.
The kernel creates it when it is needed. A program can only write there, and the others cannot
read it. If the power is cut, each file is as it was before or after the change, never halfway.
Names can have letters without accents, digits, `-`, `_` and `.`, but not start or end with a dot.

Each program can have 256 files and 64 MiB. The dates of the files are those of 1980 until the
board knows the time. Writing wears the card out: rather than saving each measure, put several
together, and save them once a minute for example.

To know the date and time:

    use programs::time::Time;

    let time = Time::wait(30_000)?;                 // until it is known, in ms
    println!("{}", time.local());                   // 2026-05-04 17:30:00
    let hour = time.local().hour;

The board has no clock of its own: it asks an internet server for the time when it connects to
the network, so it takes a few seconds, or never knows it without internet. `Time::now()` does
not wait, and gives `None` until then. `local` uses the time zone in the settings. To measure how
long something takes, use `uptime_ms`, which never jumps.

And, to use the network:

    use programs::net::{self, Connection};

    let address = net::wait(60_000)?;               // until there is a network, in ms
    let mut connection = Connection::open("example.com", 80)?; // or an IP address
    connection.send(b"GET / HTTP/1.0\r\nHost: example.com\r\n\r\n")?;
    let answer = connection.receive_to_end()?;      // until the other end finishes
    let count = connection.receive(&mut buffer)?;   // or in chunks: 0 is the end

`receive` waits for 30 seconds at most, or whatever `connection.timeout_ms` says. If the
board loses the Wi-Fi, the connections are lost: they give `Error::Lost`, and new ones have to
be opened after `net::wait`. Nothing is encrypted, so `https` pages cannot be read, and what is
sent can be seen on the way.

Programs can also be servers:

    use programs::net::Listener;

    let listener = Listener::open(8080)?;           // less than 49152, and not the one of the page
    let mut connection = listener.accept()?;        // waits for somebody
    let (address, port) = connection.remote()?;

The port goes on when the Wi-Fi is lost and comes back, and it is free again when the program
ends. Up to 8 connections can wait to be accepted; the next ones have to try again. To attend to
several at once, `accept_within(10)` waits for 10 ms at most, and `receive` does not wait if
`timeout_ms` is 0. For web pages, the library already does it:

    use programs::web::{Answer, Server};

    let mut server = Server::open(8080)?;
    loop {
        server.attend(1000, |request| match (request.method, request.path) {
            ("GET", "/") => Answer::page("<h1>Hello</h1>".into()),
            _ => Answer::not_found(),
        })?;
    }

Keep in mind that anyone on the network can connect to a server.

Programs can use the pins of the 40-pin connector too:

    use programs::pin::{Input, Output, Pull};

    let mut led = Output::open(17, false)?;         // GPIO 17, turned off
    led.set(true);
    let button = Input::open(27, Pull::Up)?;        // the button goes between the pin and GND
    if !button.is_high() { /* it is pressed */ }

The green LED of the board is one more output, which needs nothing connected:

    use programs::pin::BOARD_LED;

    let mut led = Output::open(BOARD_LED, true)?;   // lit, as when no program uses it

The pins are GPIO 2 to 13 and 16 to 27; the others belong to the board, to the serial port or to
what identifies the boards plugged in on top. GPIO 2 and 3 have a fixed resistor that pulls them
up. Each pin is only for one program at a time. When the
program ends, even because of an error, or if the kernel stops, the pin is an input again. The
library checks the level when it is asked to, and `sleep_ms` takes 10 ms at least, so it is not
for fast signals.

**The pins work at 3.3 V: 5 V damage the board.** Each output gives 16 mA at most, so a LED needs
a resistor, of 330 ohms for example, and a motor or a relay cannot be connected directly.

Sensors, small screens and other devices can be connected through I2C, with two wires that all
of them share:

    use programs::i2c::Device;

    let mut sensor = Device::open(0x48)?;           // the address of the device
    let mut value = [0; 2];
    sensor.write_read(&[0], &mut value)?;           // asks for register 0, and reads it
    sensor.write(&[1, 0x60])?;                      // writes in register 1

SDA goes to GPIO 2 and SCL to GPIO 3, and they need no resistors, as the board has them. The
device has to work at 3.3 V too. Its address, from 0x08 to 0x77, is in its documentation, and the
example `i2c` shows which ones answer. If there is nothing there, the transfer gives
`Error::NotFound`. Each address is only for one program at a time, and while one is open those two
pins cannot be used for anything else. Up to 4096 bytes can be sent or read at once, at 100 kHz,
or at 400 kHz with `Device::open_fast`. Devices that hold the clock to ask for time may not work
well, because of a fault in the chip of the board.

All this is done with system calls, described in `programs/src/abi.rs`. The limits are:

- 255 running programs, and 16 open files, directories, programs, connections, ports, pins
  or I2C devices for each of them. All of them together, 32 connections.
- 64 KiB of stack per program.
- All the free memory except 32 MiB, which are reserved for the kernel. Each region is at most
  128 MiB, and takes up a power of two.
- `f32` and `f64` work, but are computed in software: the floating-point registers cannot be
  used.

## Administration page

The board has a web page to manage it from any browser. To turn it on, add a user and a password,
from 8 to 64 characters, to `settings.txt`:

    admin.user=admin
    admin.password=...

Then open `http://zeroos.local:88/`, or the same with the address of the board. For another
port, from 1 to 49151, there is `admin.port`. Without a user and a password there is no page.

| Section  | What it is for                                                              |
| -------- | --------------------------------------------------------------------------- |
| Overview | State of the board: load, memory, temperature, card, network                |
| Programs | Starting, stopping, adding and removing them, and which start by themselves |
| Schedule | What the board does by itself at certain times: see [Schedule](#schedule)   |
| Files    | Uploading, downloading, editing, renaming, copying, moving, removing files  |
| Wi-Fi    | The current connection, and the networks nearby                             |
| Settings | `settings.txt`, as a form or as text                                        |
| Update   | Installing a kernel and programs                                            |
| Backup   | A copy of what is yours on the card, in a single file, and putting it back  |
| Console  | What the board says, as it comes out; "Screen" shows an exact copy of its screen, also without a monitor |
| Logs     | The messages of each start: all, only the problems or those of one origin   |

It can also restart the board and turn it off; to start it again, unplug it and plug it in.

A new kernel and new settings are on trial, as with `make update`: the board restarts, and the page
confirms them by itself if it can sign in again. Otherwise, the board goes back to the previous ones
after 3 minutes. If the address or the port changes, the page gives the link to the new one, where
you have to sign in and press "Keep". Which programs start by themselves is saved without a restart.

What the board needs to start can be read but not changed in "Files": the `system` directory, the
files of the firmware, `settings.txt`, which is changed in "Settings", and `crontab.txt`, in "Schedule".

To move something to another folder, press "Move" next to it, or mark several things on a wide
screen and press "Move" above. This way, a program of `examples`, or of any other folder, is
moved to `programs` when it is needed.

"Copy" works the same way, only with files, and leaves the original where it was. A single file can be
given another name: in the same folder, `hello-copy.elf` is suggested. The board copies it by itself, so
it does not go through the network. The files that the board needs to start can be copied too.

Text files of up to 1 MiB open in an editor by pressing their name. Code is shown in colours: Rust, C,
JavaScript, Python, shell, HTML, CSS, JSON, TOML and YAML, up to 100 KiB.

If a program is removed or moved out of `programs`, it is also taken out of the settings, so that the
board does not try to start it; if its name changes, it changes there too. The jobs of "Schedule" stay,
marked as "not on the card".

If the power goes out just while something is being renamed or moved, it may be left with both names.
Nothing is lost, but check the card on a computer (`fsck.fat` or `chkdsk`) before removing either
of them.

Files over 1 MiB are sent and copied in pieces, under a name that ends in `.part` until they are complete. When
they are sent, the log says how long it took, and what took the time: receiving the pieces, checking them, writing
them on the card, or waiting for the next one. "Cancel" stops the transfer and removes what had
arrived or been copied; if there was already a file with that name, it stays as it was. Smaller files are sent in
one go: the one on its way arrives, and those after it are not sent.

"Backup" downloads in a single ZIP file, which any computer can open, what you choose: the settings, the
schedule, the programs, what they have saved and, if you want, the other files of the card. To put it
back, drop the file in the same section: you can choose again, and the whole file is checked before
anything changes. What the card has with the same names is replaced, and the rest stays. The settings
come last, on trial if needed. The file has the passwords and the key inside, without encryption: keep it
somewhere safe.

To move to another card, make it with `make sdcard`, with the Wi-Fi and the user and password of the page
in its `settings.txt`. When the page opens, restore the backup. The kernel and the firmware are not in it.

Sizes count by 1024, in KiB and MiB. A file manager that counts by 1000 shows a larger number for
the same file: 71.0 MB are 67.7 MiB.

The page is part of the kernel, and does not use HTTPS. Instead, the password never goes over the
network: the browser only proves that it knows it, and both ends get a key from it to encrypt and
sign everything they ask and answer. After 5 wrong passwords from the same address, it has to wait
for 30 seconds, and a session ends after 10 minutes without use. Even so:

- Whoever records a sign-in can try out passwords on their own computer. Choose a long one.
- Without HTTPS, the browser cannot know whether somebody on the network has changed the page before
  it arrives. Use it only on a network that you trust, and do not open the port to the internet.
- Whoever has the card can read the password, like the one of the Wi-Fi.

## Schedule

The board can start and stop programs, or restart itself, at certain times. In "Schedule", on the
[administration page](#administration-page), press "Add job" and choose when and what: every few
minutes or hours, every day, on some days of the week, or once a month. The next times are shown
before saving it. Each job can be switched off without removing it, or done at once to try it out, and
the table tells how it went the last time.

The jobs are in `crontab.txt`, in the root of the card, with the format of the cron of Linux. In "Text"
the whole file can be edited:

    # minute hour day month weekday  what
    0 8 * * 1-5       start lights on
    0 23 * * *        stop lights
    */15 9-17 * * *   start storage
    # 0 4 * * 0       reboot

Each field can be `*`, a number, a range such as `1-5`, a list such as `1,15`, or steps such as `*/15` and
`8-20/2`. Months and weekdays can also be `jan` or `mon`, and Sunday is 0 or 7. If both the day of the
month and the weekday are chosen, either of them is enough. `@hourly`, `@daily`, `@weekly`, `@monthly` and
`@yearly` can be used too. A line with a `#` in front is a comment or, if it would be a job without it,
one that is switched off.

What can be done is:

| Command                         | What it does                                        |
| ------------------------------- | --------------------------------------------------- |
| `start <program> [arguments]`   | Starts it, unless it is already running             |
| `stop <program>`                | Stops it, if it is running                          |
| `restart <program> [arguments]` | Starts it, stopping it first if it is running       |
| `reboot`                        | Restarts the board, if it has been on for 5 minutes |

It is the same as doing it in "Programs": a program that fails is started again, without waiting for the
next time. The arguments are a text that the program gets with `process::arguments()`.

The times are those of the [time zone](#network) of the board. When the clocks go forward, a job
at a time that does not exist that day is done right after the change; when they go back, it is not done
twice. The board needs to know the time: until the network tells it, nothing is done, and what should have
been done while the board was off is not done later. Each job that is done leaves a line in the
[log](#log). There can be up to 100 jobs.

## From the computer

The same things can be done with `make`, from the directory of the project. The key of
`make key` proves that it is you. The orders go to `zeroos.local`: if the board has another name, or
the computer does not find it by name, add `BOARD` with the name or the address:

    make logs BOARD=192.168.1.50

To avoid writing it each time, `export BOARD=192.168.1.50` leaves it chosen in that terminal. The
orders go through the same port as the page, even if there is no page. If `admin.port` is not 88, it
has to be said: `BOARD=zeroos.local:8080`.

### Updating

Once the board is connected to the Wi-Fi, the kernel and the programs can be updated without
taking out the microSD card. If there is no key yet, create it, only once:

    make key

It shows a line such as `update.key=...`, which must be added to `settings.txt` on the card.
The computer keeps the key in the file `update.key`, which is not part of the project. From
then on:

    make update

It builds the kernel and the programs and sends them. If the kernel has changed, the board
checks it, writes it to the card, restarts to try it out and, if the computer can connect to
it again, keeps it. Then it writes the programs that have changed and, without restarting the
board, starts again those that were running and those that start with it. Last, it writes the examples
and the sources that have changed in the `examples` directory; one that has been moved to `programs` is not changed
there, unless it is chosen with `EXAMPLES`. All of it takes less than a minute.

The card has two kernels, `system/kernel-a.img` and `system/kernel-b.img`, of 1 MiB each. The
new one is always written in the place of the one that is not used, so the board can still
start if the power is cut. If the new kernel stops, the watchdog of the chip restarts the
board within 15 seconds with the previous one; if it is not confirmed, the board goes back
by itself after 3 minutes. If it stops before starting the watchdog, unplug the board and
plug it in again.

Only whoever has the key can update the board: each update is signed, and cannot be
repeated. It is not encrypted, but neither the kernel nor the programs have anything secret.
Like the password, the key can be read by anyone who has the card. Without `update.key` in
`settings.txt`, the board does not accept updates.

Programs that are no longer in the project are not deleted from the card: see
[Programs of the board](#programs-of-the-board). The firmware still has to be copied to the card by
hand.

### Programs of the board

To see how the programs of the board are:

    make programs

    * hello  ended with code 0, 2 min ago
    * web    running for 2 min
      led    not started
    (*: it starts with the board)

To start one of them, stop it, or both, add its name:

    make programs START=led
    make programs STOP=web
    make programs RESTART=web

A program stops whatever it is doing, along with the ones it has started, and its memory,
connections, ports and pins are free again. It stays stopped until it is started again or the
board restarts: what starts with the board is chosen in `programs.startup`. What the programs
write is in the [log](#log), and can also be seen as it comes out:

    make watch

It starts with the last messages, and goes on until Ctrl+C, even if the board restarts. They are
those of the screen, so there are those of the kernel too.

To remove programs from the card, when they are not running:

    make programs REMOVE="led web"

They are also taken out of `programs.startup` and the other settings. What they have saved stays: see
[Files of the programs](#files-of-the-programs).

To restart the whole board, use `make restart`.

### Files of the programs

To see what the programs have saved, bring it to the computer, send it or remove it:

    make files
    make files GET=storage
    make files GET=storage/starts.txt
    make files SEND=storage/starts.txt
    make files REMOVE=storage/starts.txt

They are brought to `build/files/storage/`, over those already there, and sent from there: a file
can be brought, changed and sent back. They can be up to 1 MiB to be sent. A program that is
running does not notice until it reads the file again, and may write over it: it is better to
stop it first.

Only whoever has the key can do it, but the files and the messages are not encrypted: they can be
seen on the way.

### Changing the settings

The settings can be changed over the network too. Edit `build/sdcard/settings.txt`, on the
computer, and send it:

    make settings

The whole file replaces the one on the card, so it must have all the settings, including the
same `update.key`: the key can only be changed on the card. The board refuses the file if
something in it is wrong. Otherwise, it restarts to try it out and, if the computer can
connect to it again, keeps it. If not, because the password is wrong for example, the board
goes back to the previous settings by itself after 3 minutes, or when it is unplugged and
plugged in again.

If `net.address` changes, the computer looks for the board at the new address too. If the
board stops having a fixed address, it looks for it by name; if it does not find it, the change
is undone.

The file is sent encrypted with the key, as it has the password of the network. The command
shows which settings change, but not their values.

## Log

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
On the [administration page](#administration-page), "Console" shows them as they come out and "Logs", those of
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

## All the settings

They are in `settings.txt`, in the root of the card, with one setting on each line. Lines that start
with `#` are comments. The file can be changed in "Settings", on the administration page, with
[`make settings`](#changing-the-settings) or on the card.

| Setting            | What it is                                      | Without it                      |
| ------------------ | ----------------------------------------------- | ------------------------------- |
| `wifi.country`     | Country, with two letters, such as `ES`         | Required                        |
| `wifi.ssid`        | Name of the Wi-Fi network                       | Required                        |
| `wifi.password`    | Its password                                    | Required                        |
| `net.hostname`     | Name on the network, without `.local`           | `zeroos`                        |
| `net.address`      | Fixed IP address, such as `192.168.1.50/24`     | The router gives one            |
| `net.gateway`      | The router, with a fixed address                | It only reaches its own network |
| `net.dns`          | Name server, with a fixed address               | The router                      |
| `time.ntp`         | Time server                                     | `pool.ntp.org`                  |
| `time.zone`        | Time zone, such as `Europe/Madrid`              | That of the country, or UTC     |
| `programs.startup` | Programs that start with it, in order           | All those in `programs`         |
| `programs.network` | Which of them wait for the network              | None waits                      |
| `programs.time`    | Which of them wait for the date and time        | None waits                      |
| `programs.delay`   | Seconds after the previous one, as in `web:5`   | No delay                        |
| `update.key`       | Key of the computer                             | Nothing works from the computer |
| `admin.user`       | User of the administration page                 | There is no page                |
| `admin.password`   | Its password, from 8 to 64 characters           | There is no page                |
| `admin.port`       | Port of the page and of the computer            | 88                              |
| `serial.colors`    | `yes`: colours in the serial port               | `no`                            |

`admin.user` and `admin.password` go together: with only one of them, the settings are not valid.

## Network

The kernel identifies the chip, starts its firmware, and shows its version and MAC address.
Then it connects to the network given in the file `settings.txt`, in the root of the microSD
card, and connects again if the connection is lost.

The country determines the channels and power it may use to transmit. The password is **not
encrypted**: anyone who has the card can read it, although programs cannot. If you can, use a
guest network.

If there is no `settings.txt`, or the network is not found, it lists the 2.4 GHz networks it
finds, from strongest to weakest. To find them it only listens: it does not transmit anything.

The network must accept WPA2 with a password (WPA2 or WPA2/3) and AES encryption. WPA3-only,
open and hidden networks do not work.

### Name and address

Once connected, the board asks the router for an IP address (DHCP) and shows it on the screen. It
can also be reached by name, from any computer on the same network:

    ping zeroos.local

To choose another name, with letters without accents, numbers and hyphens, add it to `settings.txt`.
With this one, the board is `kitchen.local`:

    net.hostname=kitchen

With several boards, give each one its own name. If the name is already taken, the board says so in
the messages and adds a number: `zeroos-2.local`. The router shows it in its list of devices with the
name in the settings.

Nothing has to be set up for the names that end in `.local`: whoever looks for one asks the whole
network, and the board answers (mDNS). Windows, macOS, iOS, recent Android versions and most Linux
distributions know how to do it; on Linux it takes Avahi, or systemd-resolved with mDNS turned on.
Browsers installed with Flatpak cannot use Avahi: if they do not find the name, use the address. The
board itself does not look for these names: the programs that connect to another device of the
network need its address.

The board only answers on the port of the [administration page](#administration-page), 88, and on
those that the programs open. Without a user and a password nor `update.key`, not even on that one.

If you want the address to be always the same, reserve it on the router or add it to
`settings.txt`:

    net.address=192.168.1.50/24
    net.gateway=192.168.1.1

`/24` tells which part of the address belongs to the network; if it is missing, 24 is used.
The `net.gateway` is almost always the router. Choose an address that the router does not
give to anybody. Before using it, the board asks for a few seconds whether somebody already
has it; if so, it does not take it and checks again every minute. With a fixed address,
internet names are asked to the gateway; if you want another server, add `net.dns=1.1.1.1`,
for example.

Many guest networks do not let devices see each other: the board gets an address there, but
neither its name nor pings reach it. It does not answer pings larger than 1472 bytes, which arrive in pieces.

The board has no clock of its own. Once it has an address, it asks a time server (NTP) and
shows the date and time. It adjusts them again every 6 hours. The server and the time zone
can be chosen in `settings.txt`:

    time.ntp=pool.ntp.org
    time.zone=Europe/Madrid

`time.ntp` is a name or an IP address. Without it, `pool.ntp.org` is used, a group of public
servers. `time.zone` is a name from the
[usual list](https://en.wikipedia.org/wiki/List_of_tz_database_time_zones), and includes
daylight saving. Without it, Central European Time is used if the country does (for ES, that
of the mainland; for the Canary Islands, set `Atlantic/Canary`); otherwise, UTC.

The time is not encrypted: do not use it for anything that depends on it being secure. The
rules of the time zones are in `src/timezones.txt`; if a country changes them,
`make timezones` updates the file with those of your computer.

The chip needs some files, which it must find in the `system/wifi` directory of the microSD
card. `make sdcard` downloads them from the Raspberry Pi OS repository; they belong to
Broadcom and are not part of this project. The Zero 2 W has been made with two chips, and the same
card works for both:

| Chip                    | In the log, as a detail        | Files                 |
| ----------------------- | ------------------------------ | --------------------- |
| 43436 or 43436P         | `chip 43430, revision 2`       | `brcmfmac43436-sdio`  |
| 43436S                  | `chip 43430, revision 1`       | `brcmfmac43436s-sdio` |

The 43436S **has not been tried on a board yet**: its files are chosen as Raspberry Pi OS does, and the rest
is the same. With any other chip the log says `firmware: unknown chip`, and everything works but the network.

## Building and testing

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
| `make timezones` | Updates the rules of the time zones                                        |
| `make clean`     | Removes everything built, including `build/sdcard` with your settings      |

`make qemu` creates a test card, `build/sd.img`, and for that it needs `sfdisk`, `mkfs.fat`
(dosfstools package) and `mcopy` (mtools package). Without a desktop, add `QEMU_DISPLAY=none`. The
emulator does not have the Wi-Fi chip, and shows `the chip does not answer`: there is no network
there.

`make test` needs the same, and takes less than a minute. First it tests on the computer the parts of
the kernel that can run there: dates, schedule, settings, encryption, updates, the card (also with
power cuts and damaged cards) and the network, with two boards joined by a cable that loses data.
Then it starts the whole kernel in the emulator: with programs that fail, with wrong settings and
without a card. To run only some of the tests: `make test ONLY=card`.

## Inside the kernel

It starts on the bare hardware, with no other system below, and does not use any external crate.

### Source files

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
| `src/space.rs`     | Memory seen by each program                                  |
| `src/elf.rs`       | Reading ELF executables                                      |
| `src/data.rs`      | What programs can do with the card                           |
| `programs/`        | The programs and their library                               |
| `examples/`        | Example programs                                             |
| `tests/`           | Tests of the kernel: "make test"                             |

**microSD card**

| File               | What it does                                                 |
| ------------------ | ------------------------------------------------------------ |
| `src/sd.rs`        | Reading and writing blocks of the microSD card               |
| `src/sdhost.rs`    | microSD card controller                                      |
| `src/fat.rs`       | Reading and replacing FAT32 files                            |
| `src/fat/write.rs` | Creating, resizing and removing FAT32 files                  |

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
| `src/net.rs`       | Network: ARP, IPv4 and ping replies                          |
| `src/dhcp.rs`      | Requesting and renewing the IP address                       |
| `src/mdns.rs`      | Name of the board on the local network, `zeroos.local`       |
| `src/dns.rs`       | Looking up the address of an internet name                   |
| `src/tcp.rs`       | TCP connections                                              |
| `src/socket.rs`    | Network connections of the programs                          |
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
| `tools/board.rs`   | For the computer: updates, settings, programs, files and log |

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
| `src/mailbox.rs`   | Requests to the GPU firmware                                 |
| `src/mmio.rs`      | Access to the registers of the chip                          |
| `sd/config.txt`    | Firmware configuration                                       |

The MMU uses an identity map: code is execute-only, constants are read-only and data is not
executable. Address 0 and the page below the stack are not mapped, so null pointers and
stack overflows raise an exception.

A fatal kernel error on any core stops the others and, after 10 seconds, restarts the board
(see [Log](#log)). An error in a program only stops that program.

### Tasks

    let name = String::from("world");
    let created = sched::spawn("greeting", move || {
        for _ in 0..3 {
            println!("hello, {name}");
            sched::sleep_ms(100);
        }
    });

A task ends when its function returns, and its memory is then freed. There is no fixed limit:
each one takes 16 KiB of stack, and `spawn` returns `false` if there is not enough memory.
They are spread over the four cores, and the timer preempts them every 10 ms if they do not
yield earlier with `sched::sleep_ms` or `sched::yield_now`.

Since a task can be interrupted and go on on another core at any time, shared data must be
protected:

- With atomics or `Lock`, if the operation is short. Inside `Lock::with` it is not possible
  to sleep or yield.
- With `Mutex`, if it is long. Whoever waits sleeps, and it only works from tasks.

### Dynamic memory

`Box`, `Vec`, `String`, `format!` and the rest of the `alloc` crate work from any task and
core:

    use alloc::{format, vec::Vec};

It uses all the free RAM after the first 2 MiB. Each request takes up a power of two, from 32
bytes to 128 MiB: asking for 5 KiB uses 8. If there is not enough memory, the kernel stops with
an error; `Vec::try_reserve` avoids it.

Memory shared with the GPU or DMA (which do not see the ARM caches) will have to be cleaned
or invalidated explicitly.

### Files on the microSD card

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

## License

ZeroOS is under the [MIT license](LICENSE): anybody can use it, change it and share it, also in commercial products,
as long as the copyright notice and the license stay with it. It comes without any warranty.

These parts are made by others, and have their own licenses:

- The font of the screen is [Spleen](https://github.com/fcambus/spleen) 8x16 2.3.0, by Frederic
  Cambus, under the 2-clause BSD license (see `font/LICENSE`).
- The firmware of the board and that of the Wi-Fi chip, which `make sdcard` downloads, belong to
  Raspberry Pi and Broadcom. They are not part of this project.
