# Toda la configuración

[ZeroOS](../../README.es.md) · [English](../en/settings.md) · [Català](../ca/settings.md) · **Español**

Está en `settings.txt`, en la raíz de la tarjeta, con un parámetro en cada línea. Las líneas que empiezan
con `#` son comentarios. El archivo se puede cambiar en "Settings", en la página de administración, con
[`make settings`](computer.md#cambiar-la-configuración) o en la tarjeta.

| Parámetro             | Qué es                                        | Si no está                      |
| --------------------- | --------------------------------------------- | ------------------------------- |
| `wifi.country`        | País, con dos letras, como `ES`               | Obligatorio                     |
| `wifi.ssid`           | Nombre de la red Wi-Fi                        | Obligatorio                     |
| `wifi.password`       | Su contraseña                                 | Obligatorio                     |
| `wifi.ssid2`          | Una segunda red, para cuando falle la primera | Solo hay una                    |
| `wifi.password2`      | Su contraseña                                 | Obligatorio si hay `wifi.ssid2` |
| `net.hostname`        | Nombre en la red, sin `.local`                | `zeroos`                        |
| `net.address`         | Dirección IP fija, como `192.168.1.50/24`     | La da el router                 |
| `net.gateway`         | El router, con una dirección fija             | Solo llega a su propia red      |
| `net.dns`             | Servidor de nombres, con una dirección fija   | El router                       |
| `time.ntp`            | Servidor de la hora                           | `pool.ntp.org`                  |
| `time.zone`           | Zona horaria, como `Europe/Madrid`            | La del país, o UTC              |
| `programs.startup`    | Programas que arrancan con la placa, en orden | Todos los de `programs`         |
| `programs.network`    | Cuáles esperan a la red para arrancar         | No espera ninguno               |
| `programs.time`       | Cuáles esperan a la fecha y la hora           | No espera ninguno               |
| `programs.delay`      | Segundos después del anterior, como `web:5`   | Sin retardo                     |
| `programs.no-network` | Programas que no pueden usar la red           | Todos pueden                    |
| `programs.no-pins`    | Programas que no pueden usar los pines        | Todos pueden                    |
| `programs.no-files`   | Programas que solo tienen sus archivos        | Todos pueden                    |
| `update.key`          | Clave del ordenador                           | Nada va desde el ordenador      |
| `admin.user`          | Usuario de la página de administración        | No hay página                   |
| `admin.password`      | Su contraseña, de 8 a 64 caracteres           | No hay página                   |
| `admin.port`          | Puerto de la página y del ordenador           | 88                              |
| `serial.colors`       | `yes`: colores en el puerto serie             | `no`                            |

`admin.user` y `admin.password` van juntos: con solo uno de los dos, la configuración no es válida.
