# Pàgina d'administració

[ZeroOS](../../README.ca.md) · [English](../en/administration.md) · **Català** · [Español](../es/administration.md)

La placa té una pàgina web per administrar-la des de qualsevol navegador. Per activar-la, afegeix un
usuari i una contrasenya, de 8 a 64 caràcters, a `settings.txt`:

    admin.user=admin
    admin.password=...

Després obre `http://zeroos.local:88/`, o el mateix amb l'adreça de la placa. Per a un
altre port, de l'1 al 49151, hi ha `admin.port`. Sense usuari i contrasenya no hi ha pàgina.

| Apartat  | Per a què serveix                                                                        |
| -------- | ---------------------------------------------------------------------------------------- |
| Overview | Estat de la placa: càrrega, memòria, temperatura, targeta, xarxa                         |
| Programs | Engegar-los, aturar-los, afegir-ne, treure'n, triar quins arrenquen sols i què poden fer servir |
| Schedule | El que la placa fa sola a certes hores: mira [Tasques programades](schedule.md) |
| Files    | Pujar, baixar, editar, canviar de nom, copiar, moure i esborrar fitxers                  |
| Wi-Fi    | La connexió actual i les xarxes properes                                                 |
| Network  | Diagnòstic, ping, traceroute, noms, ports, connexions i aparells de la xarxa local       |
| Settings | `settings.txt`, com a formulari o com a text                                             |
| Update   | Instal·lar un kernel i programes                                                         |
| Backup   | Una còpia del que és teu a la targeta, en un sol fitxer, i recuperar-la                  |
| Console  | El que diu la placa, a mesura que surt; «Screen» mostra una còpia exacta de la seva pantalla, també sense monitor |
| Logs     | Els missatges de cada arrencada: tots, només els problemes o els d'un sol origen         |

També pot reiniciar la placa i apagar-la; per tornar-la a engegar, desendolla-la i endolla-la.

Un kernel nou i una configuració nova queden a prova, com amb `make update`: la placa es reinicia, i
la pàgina els confirma sola si pot tornar a entrar. Si no, la placa torna als anteriors al cap de 3
minuts. Si canvia l'adreça o el port, la pàgina dona l'enllaç nou, on has d'entrar i prémer "Keep".
Els programes que arrenquen sols i el que poden fer servir es desen sense reiniciar.

El que la placa necessita per arrencar es pot llegir però no canviar a "Files": la carpeta `system`,
els fitxers del firmware, `settings.txt`, que es canvia a "Settings", i `crontab.txt`, a "Schedule".

Per moure una cosa a una altra carpeta, prem "Move" al costat, o marca'n unes quantes en una
pantalla ampla i prem "Move" a dalt.

Els programes només funcionen des de `programs`, i a "Files" aquesta carpeta només es pot mirar i copiar-ne
fitxers. Hi entren amb "Add program", a "Programs"; amb "Move to programs", al costat de qualsevol fitxer
`.elf` o `.lua` d'una altra carpeta; amb "Update"; amb una còpia de seguretat, o des de l'ordinador. La placa els
comprova abans: el que no és un programa, o és per a una altra versió de ZeroOS, no hi entra, i el que
ja hi havia es queda.

La placa recorda on era abans un programa: "Move back to /examples", a la carpeta `programs` o a
"Programs", l'hi torna, i abans el para si està en marxa. Si no ho sap, com amb un que
s'hagi afegit des de l'ordinador, el botó és "Move to another folder", i pregunta a quina.

"Copy" va igual, només amb fitxers, i deixa l'original on era. Si és un de sol, se li pot posar un altre
nom: a la mateixa carpeta, proposa `hello-copy.elf`. La placa fa la còpia sola, sense passar per la
xarxa. Els fitxers que la placa necessita per arrencar també es poden copiar.

Els programes [en Lua](programs.md#en-lua) es poden canviar des d'aquí. "Edit", a "Programs", obre el text, i "Save and
restart" l'executa amb els canvis. Si el programa té carpeta pròpia, que hi entra amb "Add folder", o amb "Move to
programs" al costat de qualsevol carpeta que tingui un `main.lua`, "Edit" obre la carpeta a "Files": allà s'hi poden afegir,
canviar i esborrar fitxers, menys el `main.lua`, que només es pot canviar.

Els fitxers de text de fins a 1 MiB s'obren en un editor prement-ne el nom, i "New file" n'escriu un de nou. El codi hi surt
en colors: Rust, C, Lua, JavaScript, Python, shell, HTML, CSS, JSON, TOML i YAML, fins a 100 KiB.

Una [base de dades](databases.md), de qualsevol mida i amb qualsevol nom, s'obre amb les seves taules quan se'n prem el nom. Pot
ser la d'un programa, a `/data`, o qualsevol altra que hagi fet goisam. "New database" en crea una sense taules a la carpeta oberta,
i l'obre. Si el nom no té extensió, s'hi afegeix `.db`.


- Prem el nom d'un camp per ordenar per ell, si té un índex, i "Filter" per veure només alguns registres. Es poden fer servir
  uns quants filtres alhora.
- Prem un registre per veure'l sencer, canviar-lo, copiar-lo o esborrar-lo. Des d'allà també pots anar al registre a què es
  refereix, i als que s'hi refereixen.
- Els registres surten en pàgines, i la placa només llegeix els de la que es veu: triga el mateix amb deu registres que amb
  cent mil. En una taula gran, "Count all" diu quants n'hi ha, i llavors també es pot anar a l'última pàgina.
- "Structure" ensenya els camps i els índexs, per afegir-ne, canviar-los el nom o esborrar-los, i per dir a quina taula es
  refereix un camp. També s'hi creen taules, se'ls canvia el nom, es buiden i s'esborren.

Mentrestant, els programes poden continuar fent servir la base de dades: fan torns amb la pàgina. Cada canvi es desa a la targeta de
seguida, tot o res, i no es pot desfer. Si un programa ha canviat un registre després que l'obrissis, el teu no s'hi desa a sobre. La
clau d'un registre no es pot canviar: copia'l, i esborra el vell. Amb un registre se'n van els que s'hi refereixen en cascada, 5.000 com
a màxim. Les dates són en temps universal (UTC). Del que fa més de 96 KiB només se'n veu una part, i es queda com està.

L'estructura té alguns límits. La clau d'una taula i el tipus d'un camp es trien quan es creen, i després no canvien. Un camp que es
refereix a una altra taula necessita un índex, que s'afegeix si no hi és, i tots els seus valors ja han de ser a l'altra taula. Amb un
camp se'n van els índexs que només el tenen a ell. Crear un índex en una taula gran triga uns segons, i un programa que mentrestant
vulgui fer servir la base de dades pot deixar d'esperar, al cap de 10 segons.

"Rename" i "Remove" són a "Programs", per als que no estan en marxa. Un programa amb un altre nom conserva
el que ha desat, i la configuració i les tasques de "Schedule" canvien amb ell. Si s'esborra o es mou a una
altra carpeta, es treu de la configuració, perquè la placa no provi d'engegar-lo, però les seves tasques
s'hi queden, marcades amb "not on the card".

Si se'n va el corrent just mentre es canvia un nom o es mou una cosa, pot quedar amb tots dos noms.
No es perd res, però revisa la targeta en un ordinador (`fsck.fat` o `chkdsk`) abans d'esborrar-ne
cap.

Els fitxers de més d'1 MiB s'envien i es copien a trossos, amb un nom acabat en `.part` fins que són complets.
Quan s'envien, el registre diu quant ha trigat, i en què s'ha gastat el temps: rebre els trossos,
comprovar-los, escriure'ls a la targeta o esperar el següent. "Cancel" atura la transferència i
esborra el que havia arribat o s'havia copiat; si ja hi havia un fitxer amb aquest nom, es queda com estava. Els més
petits s'envien d'un sol cop: el que s'està enviant arriba, i els següents ja no s'envien.

"Network" té les eines de sempre, fetes servir des de la placa:

- **Diagnosis** comprova amb un botó el senyal de la Wi-Fi, l'adreça, el router, internet, els noms i l'hora, i diu
  què falla i què s'hi pot fer. Per fer-ho, mira si responen 1.1.1.1 (Cloudflare) i 8.8.8.8 (Google), i pregunta al servidor de noms per `example.com`.
- **Speed** mesura a quina velocitat van les dades entre la placa i l'aparell amb el navegador, en els dos sentits. No és la velocitat de
  la connexió a internet. Si aquest aparell també fa servir la Wi-Fi, se la reparteixen, i el resultat és més baix.
- **Ping** diu si algú respon i quant triga. Molts aparells no responen als pings encara que estiguin engegats.
- **Traceroute** ensenya els encaminadors que hi ha fins a un lloc. Els que no responen surten sense nom.
- **Name lookup** pregunta al servidor de noms, o a un altre, per un nom o una adreça: les seves adreces, els servidors de
  correu, els textos, etc.
- **Port** diu si un aparell accepta connexions en un port TCP: obert, tancat o sense resposta, que sol voler dir que
  l'aparell està apagat o que hi ha un tallafoc pel mig. Un port obert no diu quin programa l'atén.
- **Connections** ensenya amb qui està connectada ara la placa per TCP, amb quin programa i des de quan, i els ports oberts a la
  placa. Si un programa no llegeix o no atén algú, ho diu. Les del kernel, com aquesta pàgina, surten amb el nom "ZeroOS".
- **Devices** pregunta per totes les adreces de la xarxa local, i així també troba els aparells que no responen als pings, amb la seva
  adreça MAC i, si es pot saber, el nom. Hi poden faltar mòbils adormits. En una xarxa de més de
  1.024 adreces només busca les més properes a la placa, i en moltes xarxes de convidats només troba el router.
- **Services** pregunta als aparells què ofereixen: impressores, televisors, carpetes compartides, pàgines web... Només hi surten els que
  ho anuncien amb mDNS, que també es diu Bonjour.
- **ARP table** té els aparells amb qui la placa ha parlat fa poc.
- **Wake** engega ordinadors de la xarxa local que estan apagats o adormits (Wake-on-LAN). Afegeix-los amb "Add" mentre estan engegats, perquè
  llavors la placa en pot trobar les adreces. L'ordinador ho ha de permetre, a la BIOS i al sistema, i normalment només funciona per cable. No
  respon al senyal: si n'has posat l'adreça IP, la pàgina ensenya quan respon als pings. La
  llista és a `computers.txt`, a l'arrel de la targeta: a cada línia, l'adreça MAC, l'adreça IP o `-`, i el nom.
  Per engegar-los a certes hores, hi ha [Schedule](schedule.md).

Aquestes eines també troben els noms d'altres aparells que acaben en `.local`. Els temps són en mil·lisegons sencers.

"Backup" baixa en un sol fitxer ZIP, que qualsevol ordinador pot obrir, el que triïs: la configuració, les
tasques programades, els programes, el que han desat i, si vols, la carpeta `shared` i els altres fitxers de la targeta, menys `tmp`. Per
recuperar-ho, deixa anar el fitxer a la mateixa secció: pots tornar a triar, i el fitxer es comprova
sencer abans de canviar res. Un programa que aquest kernel no pot executar no es recupera, i la pàgina ho diu. El que la targeta té amb els mateixos noms se substitueix, i la resta es
queda. La configuració va al final, a prova si cal. El fitxer porta a dins les contrasenyes i la clau,
sense xifrar: guarda'l en un lloc segur.

Per passar a una altra targeta, fes-la amb `make sdcard`, amb la Wi-Fi i l'usuari i la contrasenya de la
pàgina al seu `settings.txt`. Quan s'obri la pàgina, recupera la còpia. El kernel i el firmware no hi són.

Les mides compten de 1024 en 1024, en KiB i MiB. Un gestor de fitxers que compti de 1000 en 1000
mostra un número més gran per al mateix fitxer: 71,0 MB són 67,7 MiB.

La pàgina forma part del kernel, i no fa servir HTTPS. En lloc d'això, la contrasenya no viatja mai
per la xarxa: el navegador només demostra que la sap. Després cada extrem obté les mateixes claus, a
partir de la contrasenya i d'un intercanvi que qui escolti no pot seguir (X25519), i tot el que es demanen i es
responen va xifrat i signat amb elles. El que algú hagi enregistrat no serveix per provar
contrasenyes, ni es pot llegir si més endavant se sap la contrasenya. Després de 5 contrasenyes dolentes des de la mateixa
adreça, ha d'esperar 30 segons, i una sessió s'acaba al cap de 10 minuts sense fer-se servir. Tot i
així:

- Sense HTTPS, el navegador no pot saber si algú de la xarxa ha canviat la pàgina abans d'arribar-hi, o
  respon en lloc de la placa. Llavors podria aconseguir la contrasenya, o provar-ne moltes: tria'n una de llarga.
  Fes-la servir només en una xarxa de confiança, i no obris el port a internet.
- Qui tingui la targeta pot llegir la contrasenya, com la de la Wi-Fi.
