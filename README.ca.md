# ZeroOS

[English](README.md) · **Català** · [Español](README.es.md)

Un sistema operatiu petit per a la Raspberry Pi Zero 2 W, escrit des de zero en Rust, sense Linux ni
cap biblioteca externa. La placa arrenca en pocs segons, es connecta al Wi-Fi, executa els programes
de la seva microSD i s'administra des del navegador o des de l'ordinador, sense pantalla ni teclat.

El codi, els missatges i la pàgina d'administració són en anglès.

## Què fa

- **Programes.** Executa alhora els de la targeta, en els quatre nuclis i cadascun a la seva memòria:
  si un falla no afecta els altres, i es torna a engegar. Es fan en Rust, amb una biblioteca per a
  fitxers, bases de dades, xarxa, HTTPS, pàgines web, pins, I2C, SPI i data i hora, i hi ha un exemple breu de cada cosa.
  També es poden fer en Go, amb [zeroos-go](https://github.com/jncss/zeroos-go/blob/main/README.ca.md),
  i en Lua, amb [zeroos-lua](https://github.com/jncss/zeroos-lua/blob/main/README.ca.md).
- **Serveis.** Hi ha programes ja fets per als altres aparells de casa, com un servidor MQTT o una carpeta de xarxa, en un projecte a
  part, [zeroos-services](https://github.com/jncss/zeroos-services/blob/main/README.ca.md): a la placa només hi poses els que vols.
- **Pàgina d'administració.** L'estat de la placa, els programes, els fitxers, el Wi-Fi, la
  configuració, les actualitzacions i els registres, des de qualsevol navegador, amb usuari i
  contrasenya.
- **Tasques programades.** Engega i atura programes, o es reinicia, a les hores que triïs, com el cron de
  Linux però sense haver de saber com s'escriu.
- **Actualitzacions per xarxa.** El kernel, els programes i la configuració es canvien sense treure la
  targeta. Un kernel nou o una configuració nova primer es proven: si la placa no torna a la xarxa,
  recupera sola els anteriors.
- **Xarxa.** Wi-Fi de 2,4 GHz amb WPA2, una segona xarxa per quan falli la primera, adreça
  automàtica o fixa, un nom com `zeroos.local`, i hora d'internet. Els programes es poden connectar
  a servidors i fer de servidor.
- **Es cuida sola.** Desa un registre a la targeta, es reinicia després d'un error fatal o si es penja,
  i està feta perquè un tall de corrent no deixi fitxers a mitges.
- **Pantalla.** Els missatges surten per HDMI, en colors, i pel port sèrie, però no calen ni l'una ni l'altre.

El que no té: USB, Bluetooth, so ni gràfics per als programes. Només funciona a la Zero 2 W, i la seva
pàgina no va xifrada: és per a una xarxa de confiança.

## Per començar

Calen una Raspberry Pi Zero 2 W, una microSD, una xarxa Wi-Fi de 2,4 GHz amb WPA2 i un ordinador amb
Linux que tingui `make`, `curl` i `rustup`, que instal·la sol tota la resta.

1. Crea la clau de les actualitzacions i compila-ho tot. Això també baixa el firmware de la placa i el
   del xip Wi-Fi:

       make key
       make sdcard

2. Crea la configuració, `build/sdcard/settings.txt`, a partir de l'exemple:

       cp sd/settings-example.txt build/sdcard/settings.txt

   Omple com a mínim això, i treu el `#` de les tres últimes línies. La de `update.key` és la que mostra
   `make key`:

       wifi.country=ES
       wifi.ssid=nom-de-la-xarxa
       wifi.password=la-teva-contrasenya
       update.key=...
       admin.user=admin
       admin.password=...

3. Formata la primera partició de la targeta (taula MBR) en FAT32 i copia-hi, a l'arrel, el
   **contingut** de `build/sdcard/`.
4. Posa la targeta a la placa i endolla-la. El LED verd queda encès, i en uns 10 segons la placa és
   a la xarxa.
5. Obre `http://zeroos.local:88/` al navegador i entra-hi. Si l'ordinador no troba el nom, fes servir
   l'adreça de la placa: surt a la pantalla, si n'hi ha, i a la llista d'aparells del router, amb el
   nom `zeroos`. Vegeu [Nom i adreça](docs/ca/network.md#nom-i-adreça).

Si la placa no arriba a la xarxa, els seus missatges diuen per què: a la pantalla o, si no n'hi ha, pel
[port sèrie](docs/ca/log.md#consola-sèrie-opcional).

A partir d'aquí, la targeta es pot quedar a la placa: els programes, la configuració i les versions
noves van per la [pàgina d'administració](docs/ca/administration.md) o
[des de l'ordinador](docs/ca/computer.md).

La targeta queda ordenada així:

    bootcode.bin, start.elf, fixup.dat, config.txt   la placa els vol aquí
    tryboot.txt                                      per provar un altre kernel
    settings.txt                                     la teva configuració
    crontab.txt                                      el que es fa a certes hores, si hi ha res
    programs/                                        els teus programes
    examples/                                        programes que no s'engeguen, i els seus fonts a src
    data/                                            el que desen els programes
    shared/                                          fitxers per a tots els programes, i per als ordinadors amb un servei
    tmp/                                             el que no han de conservar: es buida a cada arrencada
    system/                                          el kernel, els seus fitxers i els registres

## Documentació

| Tema                                                | Què hi ha                                                                                      |
| --------------------------------------------------- | ---------------------------------------------------------------------------------------------- |
| [Programes](docs/ca/programs.md)                    | Engegar-los, escriure'ls i què poden fer: fitxers, xarxa, pins, I2C, SPI, hora                 |
| [Bases de dades](docs/ca/databases.md)              | Desar registres en taules, i buscar-los                                                        |
| [Programes propis](docs/ca/projects.md)             | Fer-los amb VSCode, sense aquest projecte, i per a diverses plaques                            |
| [Pàgina d'administració](docs/ca/administration.md) | La pàgina web, secció per secció, i com està protegida                                         |
| [Tasques programades](docs/ca/schedule.md)          | El que la placa fa sola a certes hores                                                         |
| [Des de l'ordinador](docs/ca/computer.md)           | Tot el que es pot fer amb `make`: actualitzacions, programes, fitxers, configuració, registres |
| [Registre](docs/ca/log.md)                          | Els missatges, el que es desa a la targeta i el port sèrie                                     |
| [Tota la configuració](docs/ca/settings.md)         | Què es pot escriure a `settings.txt`                                                           |
| [Xarxa](docs/ca/network.md)                         | Wi-Fi, nom, adreça, hora, i què en poden fer els programes                                     |
| [Compilar i provar](docs/ca/building.md)            | Les ordres de `make`, l'emulador i les proves                                                  |
| [El kernel per dins](docs/ca/kernel.md)             | Com funciona per dins, i què fa cada fitxer del codi                                           |

## Llicència

ZeroOS té la [llicència MIT](LICENSE): tothom el pot fer servir, modificar i compartir, també en productes comercials,
mentre s'hi mantinguin l'avís de copyright i la llicència. Es dona sense cap garantia.

Aquestes parts són fetes per altres, i tenen les seves pròpies llicències:

- La font de la pantalla és [Spleen](https://github.com/fcambus/spleen) 8x16 2.3.0, de Frederic Cambus,
  amb llicència BSD de 2 clàusules (vegeu `font/LICENSE`).
- El firmware de la placa i el del xip Wi-Fi, que baixa `make sdcard`, són de Raspberry Pi i de
  Broadcom. No formen part d'aquest projecte.
