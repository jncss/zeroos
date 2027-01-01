# From the computer

[ZeroOS](../../README.md) · **English** · [Català](../ca/computer.md) · [Español](../es/computer.md)

What the [administration page](administration.md) does can also be done with `make`, from the directory
of the project. The key of `make key` proves that it is you. The orders go to `zeroos.local`: if the board has another name, or
the computer does not find it by name, add `BOARD` with the name or the address:

    make logs BOARD=192.168.1.50

To avoid writing it each time, `export BOARD=192.168.1.50` leaves it chosen in that terminal. The
orders go through the same port as the page, even if there is no page. If `admin.port` is not 88, it
has to be said: `BOARD=zeroos.local:8080`.

With several boards, give each one its own name, with `net.hostname`. If one has another key, add its file:
`make update BOARD=kitchen.local KEY=kitchen.key`.

## Updating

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

The card has two kernels, `system/kernel-a.img` and `system/kernel-b.img`, of 1.5 MiB each. The
new one is always written in the place of the one that is not used, so the board can still
start if the power is cut. If the new kernel stops, the watchdog of the chip restarts the
board within 15 seconds with the previous one; if it is not confirmed, the board goes back
by itself after 3 minutes. If it stops before starting the watchdog, unplug the board and
plug it in again.

Cards made before 2027-01-02 have 1 MiB for each kernel. The board makes them larger by itself, one
in each of the next two updates, if there is room on the card. Before it can be sent a kernel of more
than 1 MiB, it needs one that knows how to do this.

Only whoever has the key can update the board: each update is signed, and cannot be
repeated. It is not encrypted, but neither the kernel nor the programs have anything secret.
Like the password, the key can be read by anyone who has the card. Without `update.key` in
`settings.txt`, the board does not accept updates.

Programs that are no longer in the project are not deleted from the card: see
[Programs of the board](#programs-of-the-board). The firmware still has to be copied to the card by
hand.

## Programs of the board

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
write is in the [log](log.md), and can also be seen as it comes out:

    make watch

It starts with the last messages, and goes on until Ctrl+C, even if the board restarts. They are
those of the screen, so there are those of the kernel too.

To remove programs from the card, when they are not running:

    make programs REMOVE="led web"

They are also taken out of `programs.startup` and the other settings. What they have saved stays: see
[Files of the programs](#files-of-the-programs).

To restart the whole board, use `make restart`.

## Files of the programs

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

## Changing the settings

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
