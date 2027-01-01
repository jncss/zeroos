# Xarxa

[ZeroOS](../../README.ca.md) · [English](../en/network.md) · **Català** · [Español](../es/network.md)

El kernel identifica el xip, n'engega el firmware i en mostra la versió i l'adreça MAC.
Després es connecta a la xarxa que digui el fitxer `settings.txt` de l'arrel de la microSD, i
s'hi torna a connectar si es talla.

El país (`wifi.country`) decideix els canals i la potència amb què pot emetre. La
contrasenya queda **sense xifrar**: la pot llegir qui tingui la targeta, però no els
programes. Si pots, fes servir una xarxa de convidats.

Hi pot haver una segona xarxa, amb `wifi.ssid2` i `wifi.password2`: si canvia el router, o la seva
contrasenya, encara es pot arribar a la placa per allà. Sempre prova primer la primera, i la segona només
si no s'hi pot connectar. Llavors es queda a la segona fins que es talla la connexió o la placa es
reinicia. A la segona xarxa l'adreça la dona sempre el router, perquè una de fixa potser no hi serviria:
s'hi pot arribar pel nom. L'apartat "Wi-Fi" de la pàgina diu quina fa servir.

Si no hi ha `settings.txt`, o no troba la xarxa, fa una llista de les xarxes de 2,4 GHz que
troba, de més forta a més fluixa. Per buscar-les només escolta: no emet res.

La xarxa ha d'acceptar WPA2 amb contrasenya (WPA2 o WPA2/3) i xifratge AES. No funciona
amb les que són només WPA3, les obertes ni les de nom ocult.

## Nom i adreça

Un cop connectada, la placa demana una adreça IP al router (DHCP) i la mostra a la pantalla. També
s'hi pot arribar pel nom, des de qualsevol ordinador de la mateixa xarxa:

    ping zeroos.local

Per triar un altre nom, amb lletres sense accents, números i guions, afegeix-lo al `settings.txt`.
Amb aquest, la placa és `cuina.local`:

    net.hostname=cuina

Si tens més d'una placa, posa un nom propi a cadascuna. Si el nom ja està agafat, la placa ho diu als
missatges i hi afegeix un número: `zeroos-2.local`. A la llista d'aparells del router surt amb el nom
de la configuració.

Per als noms que acaben en `.local` no cal preparar res: qui en busca un ho pregunta a tota la xarxa,
i la placa respon (mDNS). En saben Windows, macOS, iOS, les versions recents d'Android i la majoria
de distribucions de Linux; a Linux cal l'Avahi, o systemd-resolved amb mDNS activat. Els navegadors
instal·lats amb Flatpak no poden fer servir l'Avahi: si no troben el nom, fes servir l'adreça. La placa,
en canvi, no busca aquests noms, tret del seu: els programes que es connecten a un altre aparell de la xarxa en necessiten
l'adreça.

La placa només respon al port de la [pàgina d'administració](administration.md), el 88, i als que
obren els programes. Sense usuari i contrasenya ni `update.key`, ni tan sols en aquell.

Si vols que l'adreça sigui sempre la mateixa, reserva-la al router o afegeix-la al
`settings.txt`:

    net.address=192.168.1.50/24
    net.gateway=192.168.1.1

El `/24` diu quina part de l'adreça és de la xarxa; si no hi és, val 24. El `net.gateway` és
la porta d'enllaç, gairebé sempre el router. Tria una adreça que el router no doni a
ningú. Abans de fer-la servir, la placa pregunta uns segons si ja la té algú; si és així,
no l'agafa i ho torna a mirar cada minut. Amb una adreça fixa, els noms d'internet els
pregunta al gateway; si vols un altre servidor, afegeix-hi `net.dns=1.1.1.1`, per exemple.

Moltes xarxes de convidats no deixen que els aparells es vegin entre ells: la placa hi té
adreça, però no s'hi arriba ni pel nom ni amb el ping. No respon als pings de més de 1472 bytes, que arriben a
trossos.

La placa no té rellotge propi. Quan té adreça, demana l'hora a un servidor (NTP) i mostra la
data i l'hora. S'hi torna a ajustar cada 6 hores. El servidor i la zona horària es poden
triar al `settings.txt`:

    time.ntp=pool.ntp.org
    time.zone=Europe/Madrid

`time.ntp` és un nom o una adreça IP. Si no hi és, fa servir `pool.ntp.org`, un grup de
servidors públics. `time.zone` és un nom de la [llista
habitual](https://en.wikipedia.org/wiki/List_of_tz_database_time_zones), i ja inclou el
canvi d'estiu. Si no hi és, val l'hora central europea si el país la fa servir (per a ES, la
de la península; per a les Canàries, posa-hi `Atlantic/Canary`); si no, UTC.

L'hora no va xifrada: no serveix per a res que depengui que sigui segura. Les connexions `https` dels
programes la fan servir, per saber si els certificats han [caducat](programs.md). Les regles de les
zones són a `src/timezones.txt`; si un país les canvia, `make timezones` actualitza el fitxer
amb les del teu ordinador.

El xip necessita uns fitxers, que ha de trobar a la carpeta `system/wifi` de la microSD.
`make sdcard` els baixa del repositori de Raspberry Pi OS; són de Broadcom i no formen
part d'aquest projecte. La Zero 2 W s'ha fabricat amb dos xips, i la mateixa targeta serveix per a
tots dos:

| Xip                 | Al registre, com a detall      | Fitxers               |
| ------------------- | ------------------------------ | --------------------- |
| 43436 o 43436P      | `chip 43430, revision 2`       | `brcmfmac43436-sdio`  |
| 43436S              | `chip 43430, revision 1`       | `brcmfmac43436s-sdio` |

El 43436S **encara no s'ha provat en cap placa**: els fitxers es trien com ho fa Raspberry Pi OS, i la resta
és igual. Amb qualsevol altre xip el registre diu `firmware: unknown chip`, i funciona tot menys la xarxa.
