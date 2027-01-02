# Programs of your own

[ZeroOS](../../README.md) · **English** · [Català](../ca/projects.md) · [Español](../es/projects.md)

To make programs, the project of ZeroOS is not needed: each one can be in a directory of its own, and
be built, sent and run on the board from VSCode. The board must already be on the network, with an
`update.key` in its settings: see [From the computer](computer.md#updating).

This is for programs in Rust. For those in Go, see
[the same guide in zeroos-go](https://github.com/jncss/zeroos-go/blob/main/docs/en/projects.md).

## Once on each computer

1. Install [Rust](https://rustup.rs) and, in VSCode, the rust-analyzer extension.
2. Install the program that talks to the boards:

       cargo install --git https://github.com/jncss/zeroos zboard

   The same command, later, updates it.
3. Copy the key of the board, the file `update.key` that `make key` created in the project of ZeroOS:

       mkdir -p ~/.config/zeroos
       cp update.key ~/.config/zeroos/

## For each program

    zboard new lamp
    code lamp

The program is in `src/main.rs`, and starts as the smallest one. **Ctrl+Shift+B** builds it, sends it to
`zeroos.local`, runs it there, stopping the previous one if it was running, and shows the messages of
the board. Without VSCode, `zboard install --watch` does the same, from the directory of the program.

"Terminal > Run Task..." has the others: running it on another board, only building it, and seeing
how the programs of the board are.

What programs can do is in [Programs](programs.md). The program stays on the card. To choose whether it
starts with the board, use "Programs", on the [administration page](administration.md), or
`programs.startup` in the [settings](settings.md): without that line, all of them start.

A program [in Lua](programs.md#in-lua) needs no directory nor anything to build: `zboard install --watch lamp.lua` sends the
file and runs it. The [interpreter](https://github.com/jncss/zeroos-lua) has to be on the board. If it has several files, put them in a directory with a `main.lua`,
and send it whole: `zboard install --watch garden`.

## Several boards

Give each one its own name, with `net.hostname` in its settings. Each program remembers in
`boards.txt` which are its boards, one on each line, and is sent to all of them:

    zboard new lamp --board kitchen.local --board garage.local

To send it to others only once:

    zboard install --board attic.local

If one of them fails, the program still goes to the others. When there are several, each message has
the name of its board before it.

The key `~/.config/zeroos/update.key` is for all the boards. If one of them has another key, save it with
the name of the board, as it is in `boards.txt` but without the port: `~/.config/zeroos/kitchen.local.key`.
With the same key on all of them, whoever takes one of the cards can control the others: for a board that
other people can reach, a key of its own is better.

## Other orders

In the directory of a program, they go to its boards. Anywhere else, to `zeroos.local`. For others,
add `--board`.

| Order                                   | What it does                                       |
| --------------------------------------- | -------------------------------------------------- |
| `zboard programs`                       | Shows how the programs of the board are            |
| `zboard programs stop lamp`             | Stops it; also `start` and `restart`               |
| `zboard programs remove lamp`           | Removes it from the card                           |
| `zboard watch`                          | Shows the messages, until Ctrl+C                   |
| `zboard files files`                    | Lists what the programs have saved                 |
| `zboard files files get lamp`           | Brings what it has saved to the directory `files`  |
| `zboard logs logs`                      | Brings the log to the directory `logs`             |
| `zboard restart`                        | Restarts the board                                 |

## Versions

`Cargo.lock` keeps the version of the library that a program was made with. `cargo update` takes the
newest one. If it is newer than the kernel of the board, the program may not start, and the board says
`it was built for a newer ZeroOS: update the kernel`.
