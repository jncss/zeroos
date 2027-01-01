# Compilar i provar

[ZeroOS](../../README.ca.md) · [English](../en/building.md) · **Català** · [Español](../es/building.md)

| Ordre            | Què fa                                                                     |
| ---------------- | -------------------------------------------------------------------------- |
| `make`           | Compila el kernel, `build/kernel8.img`, els programes i els exemples       |
| `make sdcard`    | Deixa a `build/sdcard` tot el que va a la targeta                          |
| `make qemu`      | L'executa a l'emulador QEMU (per sortir: Ctrl-A i després X)               |
| `make test`      | Prova el kernel a l'ordinador i a l'emulador                               |
| `make key`       | Crea la clau de les actualitzacions, o la mostra                           |
| `make update`    | Envia el kernel, els programes i els exemples a la placa                   |
| `make settings`  | Envia la configuració                                                      |
| `make programs`  | Mostra els programes de la placa, i els engega, els atura o els esborra    |
| `make files`     | Mostra el que han desat els programes, i ho baixa, ho envia o ho esborra   |
| `make watch`     | Mostra els missatges de la placa a mesura que surten, en colors            |
| `make logs`      | Baixa els registres                                                        |
| `make restart`   | Reinicia la placa                                                          |
| `make objdump`   | Desassembla el kernel                                                      |
| `make authorities` | Actualitza les autoritats en què confien els programes per a `https`     |
| `make timezones` | Actualitza les regles de les zones horàries                                |
| `make clean`     | Esborra tot el compilat, també `build/sdcard` amb la teva configuració     |

`make` també mostra quant ocupa el kernel de l'1,5 MiB que té a la targeta. A partir de 1300 KiB avisa, i
un kernel que no hi cap ni s'envia ni es posa en cap targeta.

El nucli porta la pàgina d'administració comprimida, i per compilar-lo cal `gzip`.

`make qemu` crea una targeta de prova, `build/sd.img`, i per això necessita `sfdisk`, `mkfs.fat`
(paquet dosfstools) i `mcopy` (paquet mtools). Sense escriptori, afegeix-hi `QEMU_DISPLAY=none`.
L'emulador no té el xip Wi-Fi, i hi surt `the chip does not answer`: allà no hi ha xarxa.

`make test` necessita el mateix, i triga cosa d'un minut. Primer prova a l'ordinador les parts
del kernel que hi poden funcionar: dates, tasques programades, configuració, xifratge,
actualitzacions, la targeta (també amb talls de corrent i targetes malmeses) i la xarxa, amb dues
plaques unides per un cable que perd dades. Després prova el que fan servir els programes per
connectar-se a altres (MQTT, web i connexions xifrades), amb servidors inventats i connexions
gravades amb OpenSSL, i el programa de l'ordinador, amb plaques inventades.

Al final engega el kernel sencer a l'emulador: amb programes que fallen, amb un de fet fora del
projecte, amb una configuració equivocada i sense targeta. En algunes d'aquestes proves el kernel té
xarxa, amb un cable i un encaminador inventats en lloc del Wi-Fi: programes que es connecten a
altres o que esperen visites, `zboard` canviant programes, fitxers, configuració i kernel, i la
pàgina d'administració en un navegador. També desendollen la placa mentre prova alguna cosa. El
navegador ha de ser Chrome o Chromium; si no n'hi ha, aquella prova se salta. Res d'això no
necessita la xarxa de debò, ni toca cap placa real.

Per fer només algunes proves: `make test ONLY=card`. El Wi-Fi mateix només es pot provar en una
placa.
