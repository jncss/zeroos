# Network

[ZeroOS](../../README.md) · **English** · [Català](../ca/network.md) · [Español](../es/network.md)

The kernel identifies the chip, starts its firmware, and shows its version and MAC address.
Then it connects to the network given in the file `settings.txt`, in the root of the microSD
card, and connects again if the connection is lost.

The country determines the channels and power it may use to transmit. The password is **not
encrypted**: anyone who has the card can read it, although programs cannot. If you can, use a
guest network.

There can be a second network, with `wifi.ssid2` and `wifi.password2`: if the router is changed, or its
password, the board can still be reached through it. The first one is always tried first, and the second
one only if it cannot connect. The board then stays on the second one until that connection is lost or it
restarts. In the second network, the router always gives the address, as a fixed one may not be good
there: the board can be reached by its name. The "Wi-Fi" section of the page tells which one it is using.

If there is no `settings.txt`, or the network is not found, it lists the 2.4 GHz networks it
finds, from strongest to weakest. To find them it only listens: it does not transmit anything.

The network must accept WPA2 with a password (WPA2 or WPA2/3) and AES encryption. WPA3-only,
open and hidden networks do not work.

## Name and address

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
board itself does not look for these names, except its own: the programs that connect to another device of the
network need its address.

The board only answers on the port of the [administration page](administration.md), 88, and on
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

The time is not encrypted: do not use it for anything that depends on it being secure. The `https`
connections of the programs use it, to know whether certificates have [expired](programs.md). The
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
