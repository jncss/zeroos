# Suggestions for ZeroOS

What could be improved, from a review of the code, the limits, the documentation and the repository
on 1 January 2027. The base is good: no external crates, no warnings of its own, and a board that
stands power cuts, hangs and bad updates.

## In short

| #  | Suggestion                                              | What for                    | Size   |
| -- | ------------------------------------------------------- | --------------------------- | ------ |
| 1  | [Automatic tests](#1-automatic-tests) (started)         | Changing things without fear | Medium |

## Protecting the work

### 1. Automatic tests

Started: `make test` checks, on the computer, the parts of the kernel that only calculate (dates,
schedule, settings, encryption, network, card) and starts the whole kernel in the emulator.

What is left is what needs a network: the emulator does not have the Wi-Fi chip. It would take a
simulated network and a browser to check the administration page, the updates and the programs that
act as servers.

## Not checked on a real board yet

These work in the emulator, or have only been checked in part:

- A fatal error, and the change of day, with the new format of the messages.
- Copying large files from the page.
- Renaming or moving a program that is started with the board.
- Signing in to the page with the exchange of keys: the code of both ends has been tried on the
  computer, one against the other.
- "Full screen" in the console of the page.
- MQTT: the client and the example have only been tried on the computer, with a Mosquitto server and
  without Home Assistant.
- PWM, which the emulator does not have: only with a made-up chip. And SPI, which has only been tried
  without any device.
- HTTPS: the library has been tried from the computer, with public pages and OpenSSL, and in the
  emulator with a recorded connection. How long it takes on the board is not known.
- What is taken away from a program, with a network: the emulator does not have one.
- A Zero 2 W with the 43436S Wi-Fi chip.
