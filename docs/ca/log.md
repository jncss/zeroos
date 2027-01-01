# Registre

[ZeroOS](../../README.ca.md) · [English](../en/log.md) · **Català** · [Español](../es/log.md)

Els missatges del kernel i els dels programes són tots iguals: quan, com és de greu, qui l'escriu i què diu.

    2026-12-31
    23:43:30.118        hello    waiting for the network
    23:43:33.268        wifi     connected (channel 7, -29 dBm)
    23:43:36.395        hello  | Hello, world!
    23:43:36.395        hello    ended with code 0
    23:43:37.030        start    ready in 7.0 s: http://zeroos.local:88/
    23:43:40.191 ERROR  blink    not found

El que escriu un programa porta una `|`. Hi ha quatre nivells:

| Nivell   | Què és                                                                 | A la pantalla |
|----------|------------------------------------------------------------------------|---------------|
| `detail` | Només serveix per buscar un problema, com ara la versió del firmware   | No hi surt    |
| (res)    | El que passa normalment                                                | Gris          |
| `WARN`   | Alguna cosa no va com hauria d'anar, però la placa continua            | Groc          |
| `ERROR`  | Alguna cosa no s'ha pogut fer. `FATAL`, si atura el kernel             | Vermell       |

La pantalla mostra els segons des de l'arrencada en lloc de l'hora. Quan la placa ja es pot fer servir, diu `ready`,
amb l'adreça de la pàgina i quants errors i avisos hi ha hagut: en verd si no n'hi ha cap i en groc si n'hi ha.
Després de 30 segons sense xarxa, ho diu.

Els missatges també es desen a la microSD, a `system/logs`, i així no es perd el que ha passat abans de desendollar
la placa. La placa no sap l'hora fins que li arriba d'internet, uns segons després d'arrencar: llavors també
l'afegeix als missatges anteriors. Sense internet, només hi ha els segons des de l'arrencada. A la
[pàgina d'administració](administration.md), «Console» els mostra a mesura que surten i «Logs», els de cada
arrencada. També es poden baixar a l'ordinador amb la mateixa clau que les actualitzacions:

    make logs

Els deixa a `build/logs/`, un fitxer per cada arrencada de la placa. L'últim és el de
l'arrencada actual. Si la placa no es connecta a la xarxa, els fitxers també es poden llegir
posant la targeta a l'ordinador.

Hi ha 16 fitxers de fins a 64 KiB: quan ja s'han fet servir tots, s'escriu sobre el més vell.
Les novetats es desen un cop per segon, de manera que en desendollar la placa es perd com a
molt l'últim segon.

Si un error atura el kernel (`***`), el missatge també es desa, a `system/logs/error.bin`.
L'arrencada següent l'afegeix al final del registre de la que ha fallat, i ho diu al seu. El
fitxer es reserva quan arrenca la placa, i s'hi escriu sense fer servir el sistema de
fitxers, que podria ser el que ha fallat. Els errors d'abans que comenci el registre, més o
menys un segon després d'arrencar, només es veuen a la pantalla.

Un cop desat l'error, la placa es reinicia sola al cap de 10 segons, que donen temps de llegir
la pantalla. Després de 3 errors seguits es queda aturada, fins que es desendolla i es torna a
endollar. Un error després d'haver funcionat 10 minuts o més no compta com a seguit. Si
l'error és d'abans que comenci el registre, la placa tampoc no es reinicia, perquè no podria
comptar-los.

Si el kernel es penja, també és un error. Un nucli que no atén el seu temporitzador durant 5
segons atura el kernel, i el missatge diu on era (`ELR`). Si cap nucli no pot fer ni això, el
watchdog del xip reinicia la placa al cap de 15 segons: llavors el registre només diu que el
kernel no ha pogut desar per què. Un programa que no acaba mai no penja el kernel.

El registre no té contrasenyes ni claus, però sí el nom de la teva xarxa Wi-Fi i, si no la
troba, els de les xarxes del voltant. Per això cal la clau per llegir-lo.

## Consola sèrie (opcional)

Els missatges també surten per la UART a 115200 baud, amb el format del [registre](log.md). Cal un
adaptador USB-sèrie **de 3,3 V** (5 V poden fer malbé la placa):

| Adaptador | Raspberry Pi      |
|-----------|-------------------|
| GND       | pin 6 (GND)       |
| RX        | pin 8 (GPIO 14)   |
| TX        | pin 10 (GPIO 15)  |

Per obrir-la, per exemple: `picocom -b 115200 /dev/ttyUSB0`.

Si la placa no arriba a la xarxa i no hi ha pantalla, aquí es veu per què. Amb `serial.colors=yes` a la
configuració, els missatges tenen colors, que no tots els terminals saben mostrar.
