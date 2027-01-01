# Suggestions for ZeroOS

What could be improved, from a review of the code, the limits, the documentation and the repository
on 1 January 2027. The base is good: no external crates, no warnings of its own, and a board that
stands power cuts, hangs and bad updates.

Everything that was suggested then is done.

## Not checked on a real board yet

These work in the emulator, or have only been checked in part:

- A fatal error, and the change of day, with the new format of the messages.
- Copying large files from the page.
- Renaming or moving a program that is started with the board.
- "Full screen" in the console of the page.
- MQTT: the client and the example have only been tried on the computer, with a Mosquitto server and
  without Home Assistant.
- PWM, which the emulator does not have: only with a made-up chip. And SPI, which has only been tried
  without any device.
- A Zero 2 W with the 43436S Wi-Fi chip.
