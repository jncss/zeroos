# Tota la configuració

[ZeroOS](../../README.ca.md) · [English](../en/settings.md) · **Català** · [Español](../es/settings.md)

És al `settings.txt`, a l'arrel de la targeta, amb un paràmetre a cada línia. Les línies que comencen
amb `#` són comentaris. El fitxer es pot canviar a "Settings", a la pàgina d'administració, amb
[`make settings`](computer.md#canviar-la-configuració) o a la targeta.

| Paràmetre             | Què és                                          | Si no hi és                      |
| --------------------- | ----------------------------------------------- | -------------------------------- |
| `wifi.country`        | País, amb dues lletres, com `ES`                | Obligatori                       |
| `wifi.ssid`           | Nom de la xarxa Wi-Fi                           | Obligatori                       |
| `wifi.password`       | La seva contrasenya                             | Obligatori                       |
| `wifi.ssid2`          | Una segona xarxa, per quan falli la primera     | Només n'hi ha una                |
| `wifi.password2`      | La seva contrasenya                             | Obligatori si hi ha `wifi.ssid2` |
| `net.hostname`        | Nom a la xarxa, sense `.local`                  | `zeroos`                         |
| `net.address`         | Adreça IP fixa, com `192.168.1.50/24`           | La dona el router                |
| `net.gateway`         | El router, amb una adreça fixa                  | Només arriba a la seva xarxa     |
| `net.dns`             | Servidor de noms, amb una adreça fixa           | El router                        |
| `time.ntp`            | Servidor de l'hora                              | `pool.ntp.org`                   |
| `time.zone`           | Zona horària, com `Europe/Madrid`               | La del país, o UTC               |
| `programs.startup`    | Programes que s'engeguen amb la placa, en ordre | Tots els de `programs`           |
| `programs.network`    | Quins esperen la xarxa per arrencar             | No n'espera cap                  |
| `programs.time`       | Quins esperen la data i l'hora per arrencar     | No n'espera cap                  |
| `programs.delay`      | Segons després de l'anterior, com `web:5`       | Sense retard                     |
| `programs.no-network` | Programes que no poden fer servir la xarxa      | Tots poden                       |
| `programs.no-pins`    | Programes que no poden fer servir els pins      | Tots poden                       |
| `programs.no-files`   | Programes que només tenen els seus fitxers      | Tots poden                       |
| `update.key`          | Clau de l'ordinador                             | Res no va des de l'ordinador     |
| `admin.user`          | Usuari de la pàgina d'administració             | No hi ha pàgina                  |
| `admin.password`      | La seva contrasenya, de 8 a 64 caràcters        | No hi ha pàgina                  |
| `admin.port`          | Port de la pàgina i de l'ordinador              | 88                               |
| `serial.colors`       | `yes`: colors al port sèrie                     | `no`                             |

`admin.user` i `admin.password` van junts: amb només un dels dos, la configuració no és vàlida.
