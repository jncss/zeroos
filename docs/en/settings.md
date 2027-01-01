# All the settings

[ZeroOS](../../README.md) · **English** · [Català](../ca/settings.md) · [Español](../es/settings.md)

They are in `settings.txt`, in the root of the card, with one setting on each line. Lines that start
with `#` are comments. The file can be changed in "Settings", on the administration page, with
[`make settings`](computer.md#changing-the-settings) or on the card.

| Setting               | What it is                                     | Without it                        |
| --------------------- | ---------------------------------------------- | --------------------------------- |
| `wifi.country`        | Country, with two letters, such as `ES`        | Required                          |
| `wifi.ssid`           | Name of the Wi-Fi network                      | Required                          |
| `wifi.password`       | Its password                                   | Required                          |
| `wifi.ssid2`          | A second network, for when the first one fails | There is only one                 |
| `wifi.password2`      | Its password                                   | Required if there is `wifi.ssid2` |
| `net.hostname`        | Name on the network, without `.local`          | `zeroos`                          |
| `net.address`         | Fixed IP address, such as `192.168.1.50/24`    | The router gives one              |
| `net.gateway`         | The router, with a fixed address               | It only reaches its own network   |
| `net.dns`             | Name server, with a fixed address              | The router                        |
| `time.ntp`            | Time server                                    | `pool.ntp.org`                    |
| `time.zone`           | Time zone, such as `Europe/Madrid`             | That of the country, or UTC       |
| `programs.startup`    | Programs that start with it, in order          | All those in `programs`           |
| `programs.network`    | Which of them wait for the network             | None waits                        |
| `programs.time`       | Which of them wait for the date and time       | None waits                        |
| `programs.delay`      | Seconds after the previous one, as in `web:5`  | No delay                          |
| `programs.no-network` | Programs that cannot use the network           | All can                           |
| `programs.no-pins`    | Programs that cannot use the pins              | All can                           |
| `programs.no-files`   | Programs that only have their own files        | All can                           |
| `update.key`          | Key of the computer                            | Nothing works from the computer   |
| `admin.user`          | User of the administration page                | There is no page                  |
| `admin.password`      | Its password, from 8 to 64 characters          | There is no page                  |
| `admin.port`          | Port of the page and of the computer           | 88                                |
| `serial.colors`       | `yes`: colours in the serial port              | `no`                              |

`admin.user` and `admin.password` go together: with only one of them, the settings are not valid.
