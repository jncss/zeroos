# Programes propis

[ZeroOS](../../README.ca.md) · [English](../en/projects.md) · **Català** · [Español](../es/projects.md)

Per fer programes no cal el projecte de ZeroOS: cadascun pot ser en una carpeta pròpia, i compilar-se,
enviar-se i engegar-se a la placa des de VSCode. La placa ja ha de ser a la xarxa, amb una
`update.key` a la configuració: vegeu [Des de l'ordinador](computer.md#actualitzar).

Això és per als programes en Rust. Per als que són en Go, vegeu
[la mateixa guia a zeroos-go](https://github.com/jncss/zeroos-go/blob/main/docs/ca/projects.md).

## Un sol cop a cada ordinador

1. Instal·la [Rust](https://rustup.rs) i, a VSCode, l'extensió rust-analyzer.
2. Instal·la el programa que parla amb les plaques:

       cargo install --git https://github.com/jncss/zeroos zboard

   La mateixa ordre, més endavant, l'actualitza.
3. Copia la clau de la placa, el fitxer `update.key` que `make key` va crear al projecte de ZeroOS:

       mkdir -p ~/.config/zeroos
       cp update.key ~/.config/zeroos/

## Per a cada programa

    zboard new llum
    code llum

El programa és a `src/main.rs`, i comença sent el més petit. **Ctrl+Maj+B** el compila, l'envia a
`zeroos.local`, l'engega allà, aturant l'anterior si estava en marxa, i mostra els missatges de la
placa. Sense VSCode, `zboard install --watch` fa el mateix, des de la carpeta del programa.

A "Terminal > Run Task..." hi ha les altres tasques: engegar-lo en una altra placa, només compilar-lo, i veure
com estan els programes de la placa.

El que poden fer els programes és a [Programes](programs.md). El programa es queda a la targeta. Per
triar si s'engega amb la placa, fes servir "Programs", a la [pàgina d'administració](administration.md),
o `programs.startup` a la [configuració](settings.md): sense aquesta línia, s'engeguen tots.

Un programa [en Lua](programs.md#en-lua) no necessita cap carpeta ni compilar res: `zboard install --watch lamp.lua` envia
el fitxer i l'executa. Cal que l'[intèrpret](https://github.com/jncss/zeroos-lua/blob/main/README.ca.md) sigui a la placa. Si té uns quants fitxers, posa'ls en una carpeta amb un
`main.lua`, i envia-la sencera: `zboard install --watch garden`.

## Diverses plaques

Posa un nom propi a cadascuna, amb `net.hostname` a la configuració. Cada programa recorda a
`boards.txt` quines són les seves plaques, una a cada línia, i s'envia a totes:

    zboard new llum --board cuina.local --board garatge.local

Per enviar-lo a d'altres només una vegada:

    zboard install --board golfes.local

Si una falla, el programa va igualment a les altres. Quan n'hi ha diverses, cada missatge porta
al davant el nom de la seva placa.

La clau `~/.config/zeroos/update.key` és per a totes les plaques. Si una té una altra clau, desa-la amb el
nom de la placa, tal com és a `boards.txt` però sense el port: `~/.config/zeroos/cuina.local.key`. Amb la
mateixa clau a totes, qui agafi una de les targetes pot controlar les altres: per a una placa a l'abast
d'altres persones, és millor una clau pròpia.

## Altres ordres

A la carpeta d'un programa, van a les seves plaques. A qualsevol altre lloc, a `zeroos.local`. Per a
d'altres, afegeix-hi `--board`.

| Ordre                                   | Què fa                                             |
| --------------------------------------- | -------------------------------------------------- |
| `zboard programs`                       | Mostra com estan els programes de la placa         |
| `zboard programs stop llum`             | L'atura; també `start` i `restart`                 |
| `zboard programs remove llum`           | L'esborra de la targeta                            |
| `zboard watch`                          | Mostra els missatges, fins a Ctrl+C                |
| `zboard files fitxers`                  | Llista el que han desat els programes              |
| `zboard files fitxers get llum`         | Baixa el que ha desat a la carpeta `fitxers`       |
| `zboard logs registres`                 | Baixa el registre a la carpeta `registres`         |
| `zboard restart`                        | Reinicia la placa                                  |

## Versions

`Cargo.lock` guarda la versió de la biblioteca amb què s'ha fet un programa. `cargo update` agafa la més
nova. Si és més nova que el kernel de la placa, pot ser que el programa no s'engegui, i la placa diu
`it was built for a newer ZeroOS: update the kernel`.
