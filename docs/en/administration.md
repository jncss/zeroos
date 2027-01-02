# Administration page

[ZeroOS](../../README.md) · **English** · [Català](../ca/administration.md) · [Español](../es/administration.md)

The board has a web page to manage it from any browser. To turn it on, add a user and a password,
from 8 to 64 characters, to `settings.txt`:

    admin.user=admin
    admin.password=...

Then open `http://zeroos.local:88/`, or the same with the address of the board. For another
port, from 1 to 49151, there is `admin.port`. Without a user and a password there is no page.

| Section  | What it is for                                                              |
| -------- | --------------------------------------------------------------------------- |
| Overview | State of the board: load, memory, temperature, card, network                |
| Programs | Starting, stopping, adding and removing them, which start by themselves, and what they can use |
| Schedule | What the board does by itself at certain times: see [Schedule](schedule.md)   |
| Files    | Uploading, downloading, editing, renaming, copying, moving, removing files  |
| Wi-Fi    | The current connection, and the networks nearby                             |
| Network  | Diagnosis, ping, traceroute, names, ports, connections, local devices       |
| Settings | `settings.txt`, as a form or as text                                        |
| Update   | Installing a kernel and programs                                            |
| Backup   | A copy of what is yours on the card, in a single file, and putting it back  |
| Console  | What the board says, as it comes out; "Screen" shows an exact copy of its screen, also without a monitor |
| Logs     | The messages of each start: all, only the problems or those of one origin   |

It can also restart the board and turn it off; to start it again, unplug it and plug it in.

A new kernel and new settings are on trial, as with `make update`: the board restarts, and the page
confirms them by itself if it can sign in again. Otherwise, the board goes back to the previous ones
after 3 minutes. If the address or the port changes, the page gives the link to the new one, where
you have to sign in and press "Keep". Which programs start by themselves, and what they can use, is saved without a restart.

What the board needs to start can be read but not changed in "Files": the `system` directory, the
files of the firmware, `settings.txt`, which is changed in "Settings", and `crontab.txt`, in "Schedule".

To move something to another folder, press "Move" next to it, or mark several things on a wide
screen and press "Move" above.

Programs only run from `programs`, and that folder can only be looked at and copied from in "Files".
They get in with "Add program" in "Programs", with "Move to programs", next to any `.elf` or `.lua` file of another
folder, with "Update", with a backup, or from the computer. The board checks them first: what is not a
program, or is for another version of ZeroOS, does not get in, and the one that was there stays.

The board remembers where a program was before: "Move back to /examples", in the folder `programs` or in
"Programs", takes it there again, stopping it first if it is running. If the board does not know, as with
one that was added from the computer, the button is "Move to another folder", and asks which one.

"Copy" works the same way, only with files, and leaves the original where it was. A single file can be
given another name: in the same folder, `hello-copy.elf` is suggested. The board copies it by itself, so
it does not go through the network. The files that the board needs to start can be copied too.

Programs [in Lua](programs.md#in-lua) can be changed here. "Edit", in "Programs", opens the text, and "Save and
restart" runs it with the changes. If the program has its own folder, which gets in with "Add folder", or with "Move to
programs" next to any folder that has a `main.lua`, "Edit" opens the folder in "Files": there, files can be added, changed
and removed, except for `main.lua`, which can only be changed.

Text files of up to 1 MiB open in an editor by pressing their name, and "New file" writes another one. Code is shown in
colours: Rust, C, Lua, JavaScript, Python, shell, HTML, CSS, JSON, TOML and YAML, up to 100 KiB.

A [database](databases.md), of any size and with any name, opens with its tables when its name is pressed. It can be one
of a program, in `/data`, or any other that goisam has made. "New database" makes one without tables in the folder that is
open, and opens it. If its name has no extension, it gets `.db`.


- Press the name of a field to sort by it, if it has an index, and "Filter" to show only some records. Several filters can
  be used at once.
- Press a record to see all of it, change it, copy it or remove it. From there you can also go to the record that it refers
  to, and to those that refer to it.
- The records are in pages, and the board only reads those of the page that is seen: it takes the same with ten records
  as with a hundred thousand. In a large table, "Count all" tells how many there are, and then the last page can be seen too.
- "Structure" shows the fields and the indexes, to add, rename or remove them, and to tell which table a field refers to.
  Tables are made, renamed, emptied and removed there too.

The programs can go on using the database meanwhile: they take turns with the page. Each change is saved on the card at once,
whole or not at all, and cannot be undone. If a program has changed a record since you opened it, yours is not saved over it. The key
of a record cannot be changed: copy it, and remove the old one. With a record go those that refer to it in cascade, 5,000 at
most. Dates are in universal time (UTC). What is longer than 96 KiB can only be seen in part, and is kept as it is.

The structure has some limits. The key of a table and the type of a field are chosen when they are made, and do not change
later. A field that refers to another table needs an index, which is added if it is missing, and all its values must
already be there. With a field go the indexes that only have it. An index in a large table takes some seconds to be made, and
a program that wants to use the database meanwhile may give up waiting, after 10 seconds.

"Rename" and "Remove" are in "Programs", for those that are not running. A program with another name keeps what
it has saved, and the settings and the jobs of "Schedule" change with it. If it is removed or moved to
another folder, it is taken out of the settings, so that the board does not try to start it, but its
jobs stay, marked as "not on the card".

If the power goes out just while something is being renamed or moved, it may be left with both names.
Nothing is lost, but check the card on a computer (`fsck.fat` or `chkdsk`) before removing either
of them.

Files over 1 MiB are sent and copied in pieces, under a name that ends in `.part` until they are complete. When
they are sent, the log says how long it took, and what took the time: receiving the pieces, checking them, writing
them on the card, or waiting for the next one. "Cancel" stops the transfer and removes what had
arrived or been copied; if there was already a file with that name, it stays as it was. Smaller files are sent in
one go: the one on its way arrives, and those after it are not sent.

"Network" has the usual tools, used from the board:

- **Diagnosis** checks with one button the Wi-Fi signal, the address, the router, the internet, the names and the time, and
  says what fails and what to do. To do it, it asks 1.1.1.1 (Cloudflare) and 8.8.8.8 (Google) for an answer, and the name server for `example.com`.
- **Speed** measures how fast the data goes between the board and the device with the browser, both ways. It is not the speed of the
  internet connection. If that device also uses the Wi-Fi, both share it, and the result is lower.
- **Ping** says whether somebody answers and how long they take. Many devices do not answer to pings even if they are on.
- **Traceroute** shows the routers on the way to a place. Those that do not answer are left without a name.
- **Name lookup** asks the name server, or another one, about a name or an address: its addresses, mail servers,
  texts, and so on.
- **Port** says whether a device accepts connections on a TCP port: open, closed, or no answer, which usually means that the
  device is off or that a firewall is in the way. An open port does not say which program attends to it.
- **Connections** shows who the board is connected to now over TCP, with which program and since when, and the ports open on the
  board. If a program does not read or attend to somebody, it says so. Those of the kernel, such as this page, are under "ZeroOS".
- **Devices** asks for every address of the local network, which also finds those that do not answer to pings, with their MAC
  address and, if it can be known, their name. Sleeping phones may be missing. In a network larger than
  1,024 addresses, only those closest to the board are searched, and in many guest networks only the router is found.
- **Services** asks the devices what they offer: printers, televisions, shared folders, web pages... Only those that announce it with
  mDNS, also called Bonjour, come out.
- **ARP table** has the devices that the board has talked to lately.
- **Wake** turns on computers of the local network that are off or asleep (Wake-on-LAN). Add them with "Add" while they are on, as then
  the board can find their addresses. The computer has to allow it, in its BIOS and in its system, and it usually works only by cable. It
  does not answer to the signal: if you have given its IP address, the page shows when it answers to pings. The
  list is in `computers.txt`, in the root of the card: on each line, the MAC address, the IP address or `-`, and the name.
  To turn them on at certain times, there is [Schedule](schedule.md).

These tools also find the names of other devices that end in `.local`. The times are in whole milliseconds.

"Backup" downloads in a single ZIP file, which any computer can open, what you choose: the settings, the
schedule, the programs, what they have saved and, if you want, the folder `shared` and the other files of the card, except `tmp`. To put it
back, drop the file in the same section: you can choose again, and the whole file is checked before
anything changes. A program that this kernel cannot run is not restored, and the page says so. What the card has with the same names is replaced, and the rest stays. The settings
come last, on trial if needed. The file has the passwords and the key inside, without encryption: keep it
somewhere safe.

To move to another card, make it with `make sdcard`, with the Wi-Fi and the user and password of the page
in its `settings.txt`. When the page opens, restore the backup. The kernel and the firmware are not in it.

Sizes count by 1024, in KiB and MiB. A file manager that counts by 1000 shows a larger number for
the same file: 71.0 MB are 67.7 MiB.

The page is part of the kernel, and does not use HTTPS. Instead, the password never goes over the
network: the browser only proves that it knows it. Each end then gets the same keys, from the password and
from an exchange that whoever listens cannot follow (X25519), and everything they ask and answer is encrypted and
signed with them. What somebody has recorded is no good for trying out passwords, nor can it be read
if the password is found out later. After 5 wrong passwords from the same address, it has to wait
for 30 seconds, and a session ends after 10 minutes without use. Even so:

- Without HTTPS, the browser cannot know whether somebody on the network has changed the page before
  it arrives, or answers in the place of the board. They could then get the password, or try out many:
  choose a long one. Use it only on a network that you trust, and do not open the port to the internet.
- Whoever has the card can read the password, like the one of the Wi-Fi.
