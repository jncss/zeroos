# Programs

[ZeroOS](../../README.md) · **English** · [Català](../ca/programs.md) · [Español](../es/programs.md)

At boot, the kernel starts the programs in the `programs` directory of the microSD
card: the files ending in `.elf`, and those [in Lua](#in-lua). To choose them, add their names to `settings.txt`:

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

## What each one can use

Programs can use the network, the pins and almost the whole card. Before running one made by others, what
it does not need can be taken away from it, in "Programs", on the administration page, or in the settings:

    programs.no-network=lamp
    programs.no-pins=lamp,web
    programs.no-files=lamp

- **Network**: connections, ports and looking up names. It can still know the date and time.
- **Pins**: also what is connected to them, such as I2C and SPI devices, and the LED of the board.
- **Files of others**: it only has its own directory. It cannot use `/tmp` nor `/shared`, or read the rest of the card,
  nor start other programs from it.

What is taken away gives `Error::Forbidden`. The programs that it starts cannot use it either, even if they
can when they start by themselves. Each change counts from the next start of the program: to stop what it is
doing now, restart it. If a program is removed from the card, its limits are forgotten.

The settings, `system` and what other programs have saved cannot be read by any program.

## In Lua

A file ending in `.lua`, which is not compiled, can also be a program, such as `programs/lamp.lua`. What runs it is
another program, the interpreter of [zeroos-lua](https://github.com/jncss/zeroos-lua), which has to be in `programs/lua.elf`:
without it, the kernel says that it is missing. There it also says how to put it on the board, and what the programs can do. Apart from that, it is like the others: `lamp` has its own name in the settings, the schedule and the log, its
own directory, `/data/lamp`, and what can be taken away from it. It can always read its own file.

There cannot be two programs with the same name: if the card has both `lamp.elf` and `lamp.lua`, the second one is not
used, and the kernel warns about it. The name of a `.lua` file can only have letters, digits, `-` and `_`.

If it has several files, it can have a directory of its own, with the name of the program: `programs/garden/main.lua` is what
runs, and `require "pump"` loads `programs/garden/pump.lua`. The program can read all that is there, but not change it: what
it saves goes in `/data/garden`. When a new version is sent, it takes the place of the old one once it is complete, so that a
power cut leaves one or the other.

## Writing them

A new card has no program in `programs`. In `examples` there is a short one for each thing that programs
can do:

| Example     | What it shows                                                         |
|-------------|-----------------------------------------------------------------------|
| `hello`     | The smallest program: prints "Hello, world!"                          |
| `time`      | The date and time, and measuring how long something takes             |
| `memory`    | Dynamic memory: lists and texts                                       |
| `storage`   | Saving files, and counting how many times it has been started         |
| `records`   | Changing parts of a file, by turns with other programs                |
| `database`  | Saving records in a database, and looking for them                    |
| `processes` | Starting other programs and waiting for their results                 |
| `client`    | Connecting to an internet server, `example.com`                       |
| `https`     | Asking a server for something through an encrypted connection          |
| `server`    | Receiving connections, on port 8081                                   |
| `chat`      | Many connections at once: a chat, on port 8082                        |
| `web`       | A web page with a button, on port 8080                                |
| `mqtt`      | The board in Home Assistant, with a switch for its green LED          |
| `blink`     | The green LED of the board: makes it blink                            |
| `led`       | Outputs: makes a LED blink, on GPIO 17                                |
| `pwm`       | PWM: dims a LED, on GPIO 18                                           |
| `button`    | Inputs: tells when a button is pressed, on GPIO 27                    |
| `i2c`       | I2C: looks for the devices that are connected                         |
| `spi`       | SPI: checks the bus, with a wire between GPIO 10 and 9                |

On the card, the examples are in the `examples` directory, where they are not started. Their
sources, such as `web.rs`, are in `examples/src`, and can be read in "Files" on the
[administration page](administration.md). To use an example, move its `.elf` file to `programs` from
there. `make` also leaves them in `build/examples`, and can put them with the programs, on the card or on a board:

    make sdcard EXAMPLES="web led"
    make update EXAMPLES=web

The easiest way to make a new one is in a directory of its own, with VSCode: see
[Programs of your own](projects.md). It can also be made inside this project: copy `hello.rs`, or another
example, from `examples/src/bin` to `programs/src/bin`, with a name of its own:

    #![no_std]
    #![no_main]

    use programs::println;

    programs::program!(main);

    fn main() {
        println!("Hello, world!");
    }

`make sdcard` builds it and leaves it in `build/sdcard/programs`. To keep the editor from
showing false errors, also add it to `programs/Cargo.toml`, as the examples are in theirs.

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
The kernel creates it when it is needed. The others cannot
read it. If the power is cut, each file is as it was before or after the change, never halfway.
Names can have letters without accents, digits, `-`, `_` and `.`, but not start or end with a dot.

Each program can have 256 files and 64 MiB. The dates of the files are those of 1980 until the
board knows the time. Writing wears the card out: rather than saving each measure, put several
together, and save them once a minute for example.

What does not have to be kept, or is for another program, goes in `/tmp`:

    file::write("/tmp/photo.jpg", photo)?;

All of them can read, change and remove what is
there, so it is no place for passwords. It is emptied each time that the board starts, also when it restarts by
itself. Together, all the programs can have 256 files and 64 MiB there, without folders.
It is on the card too, so that writing there also wears it out.

What is for people goes in `/shared`. It stays, and can have folders inside:

    file::create_directory("/shared/measures")?;    // true, or false if it was already there
    file::append("/shared/measures/2027.csv", line)?;
    file::rename("/shared/new.csv", "/shared/old.csv")?;    // it replaces the one there was
    let info = file::info("/shared/old.csv")?;      // info.size, info.date, info.is_directory
    file::remove_directory("/shared/empty")?;
    let bytes = file::free_space()?;                // what still fits there

All the programs can also read, change and remove what is there, with any name that the card allows. There is
no other limit than the space of the card, of which 16 MiB are kept for the rest. It can be seen in "Files", on
the administration page, and with [webdavd](https://github.com/jncss/zeroos-services) the computers of the
network open it as a folder of their own. `rename` also works with the files of the program and those in `/tmp`.
A program cannot write anywhere else.

To change a part of a large file without writing the rest again:

    use programs::file::Editable;

    let mut file = Editable::open("/shared/records.bin")?;      // or creates it
    let count = file.read_at(4096, &mut record)?;   // from a position on
    file.write_at(4096, record)?;                   // over what there is, or at the end
    file.set_size(8192)?;                           // shorter, or longer with zeros

It works where the program can write, and the limits are the same. When `write_at` returns, it is on the card. If
the power is cut before, what is added at the end will be there whole or not at all, but what was written over
something else may be there only in part, in blocks of 512 bytes: whoever needs all of it or nothing has to write it
somewhere else first. If somebody replaces or removes the file, the error is `NotFound` from then on.

Several programs can have the same file open, and each one sees at once what the others do. So that they do not
get in the way of each other, they can take turns:

    let file = file.lock_to_write(10_000)?;         // waits 10 s at most, or Error::Timeout

Until this `file` is dropped, or the program ends for whatever reason, nobody else that asks for it has it. With
`lock_to_read` many can read at once, and nobody writes. It does not stop those that do not ask.

For data that has to be looked for, a file can be a database, with tables made of structs: see
[Databases](databases.md).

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
be opened after `net::wait`. Nothing of this is encrypted: what is sent can be seen on the way.

The programs of the same board can also connect to each other, with the address `localhost` or the name of the
board: what they send does not go out through the Wi-Fi, but the board has to be connected to it.

For `https` addresses, which are those of nearly all the services on the internet, and also for `http` ones:

    use programs::http::Request;

    let answer = Request::get("https://example.com/data?day=1").send()?;
    println!("{}: {}", answer.status, answer.text());      // 200 if everything went well
    let answer = Request::post("https://example.com/new", b"{}")
        .header("Content-Type", "application/json")
        .send()?;

Redirections are not followed: with a status such as 301, the new address is in
`answer.header("Location")`. For anything else that is encrypted and is not the web, there is
`tls::Connection`, which is used like that of `net`; and `random::bytes` gives random numbers that are good
for keys.

The server has to prove who it is, with a certificate for that name signed by one of the authorities
that browsers trust. If it does not, the error is `Error::Untrusted` and the request is not sent. That
is also what happens with the devices at home that sign their own certificate. Keep in mind that:

- It is TLS 1.3, which is from 2018. Servers that only have older versions give `Error::Refused`. For some of
  those with TLS 1.2, set `request.is_older = true`: only for that server, and if there is no other way.
- The dates of the certificates are checked, so the board has to know the time: it waits for it for
  half a minute. As the time comes without encryption, somebody on the way could change it, and make
  a certificate that has expired look right.
- It does not check whether a certificate has been revoked before its date.
- It has been written for this project and compared with other implementations, but no expert has
  reviewed it. Do not trust it with anything whose loss would be serious.
- The list of authorities is inside each program, and takes up 70 KiB. To bring it up to date, run
  `make authorities` and build the programs again.

For protocols that are encrypted in some other way, `programs::crypto` has the pieces: SHA-2, HMAC, X25519,
Ed25519, P-256, ML-KEM, ChaCha20-Poly1305 and AES. Joining them well is hard: use them only if nothing else will do.

Programs can also be servers:

    use programs::net::Listener;

    let listener = Listener::open(8080)?;           // less than 49152, and not the one of the page
    let mut connection = listener.accept()?;        // waits for somebody
    let (address, port) = connection.remote()?;

The port goes on when the Wi-Fi is lost and comes back, and it is free again when the program ends.
Up to 32 connections can wait to be accepted; the next ones have to try again.

Like this, each one waits for the one before to finish. To attend to many at once, up to 50, there
is `Server`:

    use programs::server::{Event, Server};

    let mut server = Server::open(1234)?;
    loop {
        match server.next(1000)? {                  // waits for something to happen, for 1 s at most
            Some(Event::Connected(client)) => server.send(client, "Hello\n"),
            Some(Event::Received(client, data)) => server.send(client, data),
            Some(Event::Left(_)) | None => {}
        }
    }

Here nobody holds up the others: `send` does not wait, and what a client has not taken yet is sent
during the next calls to `next`. What a client sends may come in several parts, or several messages
in one, so the program has to look for where each one ends: the example `chat` does it with lines. A
client that does not read is disconnected when there are 256 KiB waiting for it; `waiting` tells how
much there is, for those who want to send less. `disconnect`, `clients` and `address` disconnect a
client, list them and tell where each one comes from.

For anything else, such as attending to clients and to a connection with another server in the same
program, `net::wait_any` waits for several connections and ports, and tells what can be done with
each one; `send_some` sends only what fits without waiting; and `Connection::start` begins a
connection without waiting for the other end to answer: `wait_any` tells when something can be sent.

A server can also have a name of its own, so that people do not have to remember its port nor that
of others: with `net::Name`, the board answers to that name too in the local network while the
program keeps it.

    use programs::net::Name;

    let name = Name::open("lamp")?;                 // http://lamp.local

If another device already has it, the log says so, and it is tried again every minute.

For web pages, the library already does it:

    use programs::web::{Answer, Server};

    let mut server = Server::open(8080)?;
    loop {
        server.attend(1000, |request| match (request.method, request.path) {
            ("GET", "/") => Answer::page("<h1>Hello</h1>".into()),
            _ => Answer::not_found(),
        })?;
    }

Keep in mind that anyone on the network can connect to a server.

A server can encrypt too, so that browsers open it with `https`. `tls::server` does not touch the network: it takes
what arrives, and leaves in `outgoing` what has to be sent, so it can be used with `Connection` and with `Server`:

    use programs::{crypto::p256::PrivateKey, random};
    use programs::tls::{issuer::Authority, server::Session};

    let key = PrivateKey::from_bytes(&random::bytes()?).ok_or(Error::Invalid)?;
    let authority = Authority::new(key, "My house", &["local"], now); // seconds since 1970
    let identity = authority.issue(other_key, &["home.local"], now).ok_or(Error::Invalid)?;

    let mut session = Session::new(vec![Rc::new(identity)], [random::bytes()?, random::bytes()?]);
    let text = session.receive(&arrived)?;          // what the visitor says, if there is something
    session.send(b"hello");                         // once session.is_ready()
    connection.send(&session.outgoing)?;            // also after receive, or if it fails
    session.outgoing.clear();

The browsers have to be given `authority.certificate()` once, and the authority has to be kept: its `key()` in
`/data`, where no other program can read it. It can only give certificates for names with the endings that it was created
with. For those of an authority that everybody knows, such as Let's Encrypt, there are `issuer::request` and
`Identity::from_pem`. To encrypt a web page that is already there, [proxyd](https://github.com/jncss/zeroos-services)
does all this without writing anything.

To send measurements to Home Assistant and similar systems, and receive orders from them, there is
MQTT. It needs a server on the network, such as Mosquitto:

    use programs::mqtt::{Client, Options};

    let mut client = Client::open(&Options {
        user: "me",
        password: "...",
        ..Options::new("192.168.1.10", "kitchen")   // the server, and a name for the program
    })?;
    client.publish("kitchen/temperature", "21.5")?; // for whoever is subscribed now
    client.retain("kitchen/light", "ON")?;          // the server keeps it for those that come later
    client.subscribe("kitchen/light/set")?;
    while let Some(message) = client.receive(1000)? { /* message.topic, message.text() */ }

Give the address of the server: names ending in `.local` are not looked up, except that of the
board itself. Each program needs a
different name, or the server closes the connection of the other one. `receive` waits for 1000 ms here,
and also tells the server that the program is still there: use it instead of `sleep_ms`, so that
no more than a minute goes by without it. With `farewell`, the server publishes a message if the program
fails or the board is unplugged. Messages are sent without confirmation (QoS 0), so those on their
way when the connection is lost may not arrive. After an error a new connection has to be opened: the easiest
way is to let the program end with it, and the kernel starts it again. **Nothing is encrypted, not
even the password**: it is only for a network that you trust.

The example `mqtt` shows all of it. The first time, it creates `/data/mqtt/mqtt.txt`: write there the
address of the server, the user and the password, in "Files" on the page, and start it again. Home
Assistant, with its MQTT integration, then shows the board by itself. Each board needs a different `name`.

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

To dim a LED or move a servo, the chip can make a pin go up and down by itself (PWM), much faster and
more precisely than a program:

    use programs::pin::Pwm;

    let mut led = Pwm::open(18, 1000)?;             // GPIO 18, 1000 times per second
    led.set_percent(25)?;
    let mut servo = Pwm::open(13, 50)?;             // a servo: 50 times per second
    servo.set_pulse_us(1500)?;                      // 1.5 ms each time: the middle

Only GPIO 12, 13, 18 and 19 can do it, and two at most: 12 and 18 share a channel, and so do 13 and
19. It starts low, and goes from 1 to 100,000 times per second. A servo needs its own 5 V supply, with its
GND joined to that of the board: only the signal goes to the pin.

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

Many screens and faster sensors use SPI:

    use programs::spi::Device;

    let mut sensor = Device::open(0, 1_000_000, 0)?; // device 0, at 1 MHz, mode 0
    let mut value = [0; 2];
    sensor.write_read(&[0x80], &mut value)?;        // sends 0x80, and reads the answer
    sensor.write(&[1, 0x60])?;                      // only sends
    sensor.transfer(&mut data)?;                    // sends, and receives at once

MOSI goes to GPIO 10, MISO to GPIO 9 and SCLK to GPIO 11. The wire that chooses the device (CS or CE)
goes to GPIO 8 for device 0, or to GPIO 7 for device 1. They have to work at 3.3 V. The speed, from
100 kHz to 50 MHz, and the mode, from 0 to 3, are in the documentation of the device. Each one is only
for one program at a time, and while one is open those pins cannot be used for anything else. Up to
4096 bytes can go in each transfer: an image for a screen has to be sent in pieces. With SPI, nothing
tells whether the device is there: if it is not, what is read has no meaning.

All this is done with system calls, described in `programs/src/abi.rs`. The limits are:

- 255 running programs, and 64 open files, directories, programs, connections, ports, names, pins,
  or I2C or SPI devices for each of them. All of them together, 128 connections.
- 64 KiB of stack per program.
- All the free memory except 32 MiB, which are reserved for the kernel. Each region is at most
  128 MiB, and takes up a power of two.
- `f32` and `f64` work, but are computed in software: the floating-point registers cannot be
  used.
