# Des de l'ordinador

[ZeroOS](../../README.ca.md) · [English](../en/computer.md) · **Català** · [Español](../es/computer.md)

El que fa la [pàgina d'administració](administration.md) també es pot fer amb `make`, des de la carpeta
del projecte. La clau de `make key` demostra que ets tu. Les ordres van a `zeroos.local`: si la placa té un altre nom, o l'ordinador no la
troba pel nom, afegeix-hi `BOARD` amb el nom o l'adreça:

    make logs BOARD=192.168.1.50

Per no escriure-ho cada vegada, `export BOARD=192.168.1.50` la deixa triada en aquell terminal. Les
ordres van pel mateix port que la pàgina, encara que no n'hi hagi. Si `admin.port` no és 88, s'ha de
dir: `BOARD=zeroos.local:8080`.

Amb diverses plaques, posa un nom propi a cadascuna, amb `net.hostname`. Si una té una altra clau, afegeix-hi el
fitxer: `make update BOARD=cuina.local KEY=cuina.key`.

## Actualitzar

Quan la placa està connectada al Wi-Fi, el kernel i els programes es poden actualitzar sense
treure la microSD. Si encara no hi ha clau, crea-la, una sola vegada:

    make key

Mostra una línia com `update.key=...`, que s'ha d'afegir al `settings.txt` de la targeta.
L'ordinador desa la clau al fitxer `update.key`, que no forma part del projecte. A partir
d'aquí:

    make update

Compila el kernel i els programes i els envia. Si el kernel ha canviat, la placa el
comprova, l'escriu a la targeta, es reinicia per provar-lo i, si l'ordinador s'hi pot tornar
a connectar, se'l queda. Després escriu els programes que hagin canviat i, sense reiniciar la
placa, torna a engegar els que funcionaven i els que s'engeguen amb ella. Al final escriu els
exemples i els fonts que hagin canviat a la carpeta `examples`; si n'has mogut algun a `programs`,
allà no es canvia, si no és que el tries amb `EXAMPLES`. En total tarda menys d'un minut.

La targeta té dos kernels, `system/kernel-a.img` i `system/kernel-b.img`, d'1,5 MiB cadascun.
El nou s'escriu sempre al lloc del que no es fa servir, de manera que la placa pot arrencar
encara que es talli el corrent. Si el kernel nou es penja, el watchdog del xip reinicia la
placa abans de 15 segons amb l'anterior; si no es confirma, la placa hi torna sola al cap de
3 minuts. Si es penja abans d'activar el watchdog, desendolla la placa i torna-la a
endollar.

Les targetes fetes abans del 2027-01-02 tenen 1 MiB per a cada kernel. La placa ho amplia sola, un
dels dos a cada una de les actualitzacions següents, si hi ha lloc a la targeta. Per enviar-li un
kernel de més d'1 MiB, abans n'ha de tenir un que ho sàpiga fer.

Només pot actualitzar la placa qui tingui la clau: cada actualització va signada i no es pot
repetir. No va xifrada, però ni el kernel ni els programes tenen res de secret. Com la
contrasenya, la clau la pot llegir qui tingui la targeta. Sense `update.key` al
`settings.txt`, la placa no accepta actualitzacions.

Els programes que ja no són al projecte no s'esborren de la targeta: mira
[Programes de la placa](#programes-de-la-placa). El firmware s'ha de continuar copiant a mà.

## Programes de la placa

Per veure com estan els programes de la placa:

    make programs

    * hello  ended with code 0, 2 min ago
    * web    running for 2 min
      led    not started
    (*: it starts with the board)

L'asterisc marca els que s'engeguen amb la placa. Per engegar-ne un, aturar-lo o totes dues
coses, afegeix-hi el nom:

    make programs START=led
    make programs STOP=web
    make programs RESTART=web

Un programa s'atura faci el que faci, juntament amb els que hagi engegat, i la seva memòria,
connexions, ports i pins tornen a quedar lliures. Continua aturat fins que es torna a engegar
o es reinicia la placa: el que s'engega amb la placa es tria a `programs.startup`. El que
escriuen els programes és al [registre](log.md), i també es pot veure a mesura que surt:

    make watch

Comença pels últims missatges i continua fins que es prem Ctrl+C, encara que la placa es
reiniciï. Són els de la pantalla: també hi ha els del kernel.

Per esborrar programes de la targeta, quan són aturats:

    make programs REMOVE="led web"

També es treuen de `programs.startup` i dels altres paràmetres. El que han desat s'hi queda: mira
[Fitxers dels programes](#fitxers-dels-programes).

Per reiniciar tota la placa, fes `make restart`.

## Fitxers dels programes

Per veure què han desat els programes, baixar-ho a l'ordinador, enviar-ho o esborrar-ho:

    make files
    make files GET=storage
    make files GET=storage/starts.txt
    make files SEND=storage/starts.txt
    make files REMOVE=storage/starts.txt

Es baixen a `build/files/storage/`, a sobre dels que ja hi hagi, i s'envien des d'allà: es pot
baixar un fitxer, canviar-lo i tornar-lo a enviar. Per enviar-los, poden fer fins a 1 MiB. Un
programa en marxa no se n'adona fins que torna a llegir el fitxer, i hi pot escriure a sobre:
val més aturar-lo abans.

Només ho pot fer qui té la clau, però els fitxers i els missatges no van xifrats: es poden veure
pel camí.

## Canviar la configuració

La configuració també es pot canviar per la xarxa. Edita `build/sdcard/settings.txt`, a
l'ordinador, i envia'l:

    make settings

El fitxer sencer substitueix el de la targeta. Per tant, hi ha de ser tota la configuració,
inclosa la mateixa `update.key`: la clau només es pot canviar a la targeta. Si el fitxer té
algun error, la placa el rebutja. Si no, es reinicia per provar-lo i, si l'ordinador s'hi pot
tornar a connectar, se'l queda. Si no s'hi pot connectar, per exemple perquè la contrasenya
no és bona, la placa torna sola a la configuració anterior al cap de 3 minuts, o quan es
desendolla i es torna a endollar.

Si canvia `net.address`, l'ordinador també busca la placa a l'adreça nova. Si la placa deixa
de tenir una adreça fixa, la busca pel nom; si no la troba, el canvi es desfà.

El fitxer s'envia xifrat amb la clau, perquè conté la contrasenya de la xarxa. L'ordre mostra
quins paràmetres canvien, però no els valors.
