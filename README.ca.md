# ZeroOS

[English](README.md) · **Català** · [Español](README.es.md)

Un sistema operatiu petit per a la Raspberry Pi Zero 2 W, escrit des de zero en Rust, sense Linux ni
cap biblioteca externa. La placa arrenca en pocs segons, es connecta al Wi-Fi, executa els programes
de la seva microSD i s'administra des del navegador o des de l'ordinador, sense pantalla ni teclat.

El codi, els missatges i la pàgina d'administració són en anglès.

## Què fa

- **Programes.** Executa alhora els de la targeta, en els quatre nuclis i cadascun a la seva memòria:
  si un falla no afecta els altres, i es torna a engegar. Es fan en Rust, amb una biblioteca per a
  fitxers, xarxa, pàgines web, pins, I2C i data i hora, i hi ha un exemple breu de cada cosa.
- **Pàgina d'administració.** L'estat de la placa, els programes, els fitxers, el Wi-Fi, la
  configuració, les actualitzacions i els registres, des de qualsevol navegador, amb usuari i
  contrasenya.
- **Tasques programades.** Engega i atura programes, o es reinicia, a les hores que triïs, com el cron de
  Linux però sense haver de saber com s'escriu.
- **Actualitzacions per xarxa.** El kernel, els programes i la configuració es canvien sense treure la
  targeta. Un kernel nou o una configuració nova primer es proven: si la placa no torna a la xarxa,
  recupera sola els anteriors.
- **Xarxa.** Wi-Fi de 2,4 GHz amb WPA2, adreça automàtica o fixa, un nom com `zeroos.local`, i hora
  d'internet. Els programes es poden connectar a servidors i fer de servidor.
- **Es cuida sola.** Desa un registre a la targeta, es reinicia després d'un error fatal o si es penja,
  i està feta perquè un tall de corrent no deixi fitxers a mitges.
- **Pantalla.** Els missatges surten per HDMI, en colors, i pel port sèrie, però no calen ni l'una ni l'altre.

El que no té: USB, Bluetooth, so, gràfics per als programes ni connexions xifrades (HTTPS). Només
funciona a la Zero 2 W, i és per a una xarxa de confiança.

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
   nom `zeroos`. Vegeu [Nom i adreça](#nom-i-adreça).

A partir d'aquí, la targeta es pot quedar a la placa: els programes, la configuració i les versions
noves van per la [pàgina d'administració](#pàgina-dadministració) o
[des de l'ordinador](#des-de-lordinador).

La targeta queda ordenada així:

    bootcode.bin, start.elf, fixup.dat, config.txt   la placa els vol aquí
    tryboot.txt                                      per provar un altre kernel
    settings.txt                                     la teva configuració
    crontab.txt                                      el que es fa a certes hores, si hi ha res
    programs/                                        els teus programes
    examples/                                        programes que no s'engeguen, i els seus fonts
    data/                                            el que desen els programes
    system/                                          el kernel, els seus fitxers i els registres

### Consola sèrie (opcional)

Els missatges també surten per la UART a 115200 baud, amb el format del [registre](#registre). Cal un
adaptador USB-sèrie **de 3,3 V** (5 V poden fer malbé la placa):

| Adaptador | Raspberry Pi      |
|-----------|-------------------|
| GND       | pin 6 (GND)       |
| RX        | pin 8 (GPIO 14)   |
| TX        | pin 10 (GPIO 15)  |

Per obrir-la, per exemple: `picocom -b 115200 /dev/ttyUSB0`.

Si la placa no arriba a la xarxa i no hi ha pantalla, aquí es veu per què. Amb `serial.colors=yes` a la
configuració, els missatges tenen colors, que no tots els terminals saben mostrar.

## Programes

En arrencar, el kernel engega els programes de la carpeta `programs` de la microSD:
els fitxers acabats en `.elf`. Per triar-los, posa'n els noms al `settings.txt`:

    programs.startup=hello,web

S'engeguen un darrere l'altre, en aquest ordre, i després funcionen tots alhora. Sense aquesta línia,
s'engeguen tots, tal com són a la targeta; sense res després del `=`, cap. S'executen en mode
usuari (EL0): cadascun només veu la seva memòria, i el kernel l'atura si prova de fer res
més. Si un programa falla (el kernel l'atura, o acaba amb un codi diferent de 0), el kernel el
torna a engegar: al cap d'1 segon, després de 2, de 4, i així fins a 5 minuts, o d'1 segon un
altre cop si havia funcionat un minut. Els que engega un altre programa són cosa seva.

Els programes s'engeguen uns segons abans que hi hagi xarxa. Cadascun també pot esperar que la placa
tingui adreça, que sàpiga la data i l'hora, o totes dues coses, i després uns segons més (fins a 3600) des
que ha arrencat l'anterior. L'ordre i tot això es canvien a "Programs", a la pàgina d'administració, o a
la configuració:

    programs.network=web,client
    programs.time=client
    programs.delay=web:5

Mentre un programa espera la xarxa o l'hora, els de darrere passen; mentre espera el seu retard, també
s'esperen. L'hora ve d'internet, just després de la xarxa: si no n'hi ha, un programa
que espera l'hora no arrenca, si no es reinicia a mà.

A `programs` només n'hi ha un: `hello`, el més petit, que escriu "Hello, world!". A `examples` n'hi
ha un de breu per a cada cosa que poden fer els programes:

| Exemple     | Què ensenya                                                           |
|-------------|-----------------------------------------------------------------------|
| `time`      | La data i l'hora, i mesurar quant triga una cosa                      |
| `memory`    | La memòria dinàmica: llistes i textos                                 |
| `storage`   | Desar fitxers, i comptar quantes vegades s'ha engegat                 |
| `processes` | Engegar altres programes i esperar-ne el resultat                     |
| `client`    | Connectar-se a un servidor d'internet, `example.com`                  |
| `server`    | Rebre connexions, al port 8081                                        |
| `web`       | Una pàgina web amb un botó, al port 8080                              |
| `blink`     | El LED verd de la placa: hi fa pampallugues                           |
| `led`       | Sortides: fa pampallugues amb un LED, al GPIO 17                      |
| `button`    | Entrades: avisa quan es prem un botó, al GPIO 27                      |
| `i2c`       | I2C: busca els aparells connectats                                    |

A la targeta, els exemples són a la carpeta `examples`, on no s'engeguen. Al costat de cadascun hi
ha el codi font, com `web.rs`, que es pot llegir a "Files" de la
[pàgina d'administració](#pàgina-dadministració). Per fer servir un exemple, mou des d'allà el seu
fitxer `.elf` a `programs`. `make` també els deixa a `build/examples`, i els pot posar amb els programes, a la targeta o a una placa:

    make sdcard EXAMPLES="web led"
    make update EXAMPLES=web

Per fer-ne un de nou, copia `hello.rs`, o un exemple, a `programs/src/bin` amb un nom propi:

    #![no_std]
    #![no_main]

    use programs::println;

    programs::program!(main);

    fn main() {
        println!("Hello, world!");
    }

`make sdcard` el compila i el deixa a `build/sdcard/programs`. Perquè l'editor no hi
marqui errors falsos, afegeix-lo també a `programs/Cargo.toml`, com el `hello`.

`main` també pot retornar un error. Llavors s'escriu, i el programa acaba amb el codi 1:

    use programs::{Error, file};

    fn main() -> Result<(), Error> {
        file::write("estat.txt", "on")?;
        Ok(())
    }

La biblioteca, `programs`, ofereix:

    extern crate alloc; // per fer servir Vec, String, format!...
    use programs::{file, process};

    let dades = file::read("/config.txt")?;           // tot el fitxer
    let mut fitxer = file::File::open("/gran.bin")?;  // o a trossos
    let llegits = fitxer.read(&mut buffer)?;
    for entrada in file::list("/programs")? { /* name, size, is_directory */ }

    let fill = process::start("/programs/hello.elf", "arguments")?;
    let resultat = fill.wait()?;                      // Exit::Code(0) si ha anat bé
    let text = process::arguments();                  // a l'altre programa

Cada programa també pot desar fitxers, a la seva carpeta de la targeta:

    file::write("estat.txt", "engegat")?;             // el fitxer sencer, fins a 1 MiB
    file::append("mesures.txt", "21.5\n")?;           // al final, o el crea
    let estat = file::read("estat.txt")?;
    file::remove("estat.txt")?;
    for entrada in file::list("")? { /* el que ha desat */ }

Els camins que no comencen amb `/` són dins d'aquesta carpeta, que per a `hello` és
`/data/hello`. El kernel la crea quan cal. Un programa només pot escriure allà, i els altres no la
poden llegir. Si es talla el corrent, cada fitxer queda com era abans o després del canvi, mai a
mitges. Els noms poden tenir lletres sense accents, xifres, `-`, `_` i `.`, però no poden començar
ni acabar amb un punt.

Cada programa pot tenir 256 fitxers i 64 MiB. Les dates dels fitxers són de 1980 fins que la placa
sap l'hora. Escriure desgasta la targeta: en lloc de desar cada mesura, ajunta'n unes quantes i
desa-les un cop per minut, per exemple.

Per saber la data i l'hora:

    use programs::time::Time;

    let time = Time::wait(30_000)?;                 // fins que se sàpiga, en ms
    println!("{}", time.local());                   // 2026-05-04 17:30:00
    let hour = time.local().hour;

La placa no té rellotge propi: demana l'hora a un servidor d'internet quan es connecta a la
xarxa. Per això triga uns segons a saber-la, i sense internet no la sap mai. `Time::now()` no
espera, i dona `None` fins llavors. `local` fa servir la zona horària de la configuració. Per
mesurar quant dura una cosa, fes servir `uptime_ms`, que no fa mai salts.

I, per fer servir la xarxa:

    use programs::net::{self, Connection};

    let adreca = net::wait(60_000)?;                  // fins que hi hagi xarxa, en ms
    let mut connexio = Connection::open("example.com", 80)?; // o una adreça IP
    connexio.send(b"GET / HTTP/1.0\r\nHost: example.com\r\n\r\n")?;
    let resposta = connexio.receive_to_end()?;        // fins que l'altre acabi
    let rebuts = connexio.receive(&mut buffer)?;      // o a trossos: 0 és el final

`receive` espera 30 segons com a màxim, o el que digui `connexio.timeout_ms`. Si la placa
perd la Wi-Fi, les connexions es perden: donen `Error::Lost`, i se n'han d'obrir de noves
després de `net::wait`. Res no va xifrat: no es poden llegir pàgines `https`, i el que s'envia
es pot veure pel camí.

Els programes també poden ser servidors:

    use programs::net::Listener;

    let listener = Listener::open(8080)?;           // menys de 49152, i no el de la pàgina
    let mut connection = listener.accept()?;        // espera que algú es connecti
    let (address, port) = connection.remote()?;

El port continua obert quan la Wi-Fi es perd i torna, i queda lliure quan el programa acaba. Fins
a 8 connexions poden esperar que les acceptin; les següents ho han de tornar a provar. Per
atendre'n unes quantes alhora, `accept_within(10)` espera 10 ms com a màxim, i `receive` no
espera si `timeout_ms` és 0. Per a pàgines web, la biblioteca ja ho fa:

    use programs::web::{Answer, Server};

    let mut server = Server::open(8080)?;
    loop {
        server.attend(1000, |request| match (request.method, request.path) {
            ("GET", "/") => Answer::page("<h1>Hola</h1>".into()),
            _ => Answer::not_found(),
        })?;
    }

Tingues en compte que qualsevol de la xarxa es pot connectar a un servidor.

Els programes també poden fer servir els pins del connector de 40:

    use programs::pin::{Input, Output, Pull};

    let mut led = Output::open(17, false)?;         // GPIO 17, apagat
    led.set(true);
    let button = Input::open(27, Pull::Up)?;        // el botó va entre el pin i GND
    if !button.is_high() { /* està premut */ }

El LED verd de la placa és una sortida més, i no cal connectar-hi res:

    use programs::pin::BOARD_LED;

    let mut led = Output::open(BOARD_LED, true)?;   // encès, com quan no el fa servir cap programa

Els pins són els GPIO del 2 al 13 i del 16 al 27; els altres són de la placa, del port sèrie o del
que identifica les plaques que s'hi endollen a sobre. El 2 i el 3 tenen una resistència fixa cap
amunt. Cada pin només és d'un programa alhora. Quan
el programa acaba, encara que sigui per un error, o si el kernel s'atura, el pin torna a ser una
entrada. La biblioteca mira el nivell quan se li demana, i `sleep_ms` triga com a mínim 10 ms: no
serveix per a senyals ràpids.

**Els pins van a 3,3 V: 5 V fan malbé la placa.** Cada sortida dona com a molt 16 mA: un LED
necessita una resistència, per exemple de 330 ohms, i un motor o un relé no s'hi poden connectar
directament.

Els sensors, les pantalles petites i altres aparells es poden connectar per I2C, amb dos fils que
comparteixen tots:

    use programs::i2c::Device;

    let mut sensor = Device::open(0x48)?;           // l'adreça de l'aparell
    let mut value = [0; 2];
    sensor.write_read(&[0], &mut value)?;           // demana el registre 0, i el llegeix
    sensor.write(&[1, 0x60])?;                      // escriu al registre 1

SDA va al GPIO 2 i SCL al GPIO 3, i no calen resistències, perquè la placa ja les té. L'aparell
també ha de funcionar a 3,3 V. La seva adreça, de 0x08 a 0x77, és a la documentació que porta, i
l'exemple `i2c` mostra quines responen. Si no hi ha res, la transferència dona `Error::NotFound`.
Cada adreça només és d'un programa alhora, i mentre n'hi ha una d'oberta aquests dos pins no es
poden fer servir per a res més. Es poden enviar o llegir fins a 4096 bytes de cop, a 100 kHz, o a
400 kHz amb `Device::open_fast`. Els aparells que aguanten el rellotge per demanar temps potser no
funcionen bé, per un defecte del xip de la placa.

Tot això es fa amb crides al kernel, descrites a `programs/src/abi.rs`. Els límits són:

- 255 programes en marxa, i 16 fitxers, carpetes, programes, connexions, ports,
  pins o aparells I2C oberts per cadascun. Entre tots, 32 connexions.
- 64 KiB de pila per programa.
- Tota la memòria lliure menys 32 MiB, que queden reservats per al kernel. Cada zona fa
  com a molt 128 MiB, i ocupa una potència de dos.
- `f32` i `f64` funcionen, però calculats per programa: no es poden fer servir els
  registres de coma flotant.

## Pàgina d'administració

La placa té una pàgina web per administrar-la des de qualsevol navegador. Per activar-la, afegeix un
usuari i una contrasenya, de 8 a 64 caràcters, a `settings.txt`:

    admin.user=admin
    admin.password=...

Després obre `http://zeroos.local:88/`, o el mateix amb l'adreça de la placa. Per a un
altre port, de l'1 al 49151, hi ha `admin.port`. Sense usuari i contrasenya no hi ha pàgina.

| Apartat  | Per a què serveix                                                                        |
| -------- | ---------------------------------------------------------------------------------------- |
| Overview | Estat de la placa: càrrega, memòria, temperatura, targeta, xarxa                         |
| Programs | Engegar-los, aturar-los, afegir-ne, treure'n i triar quins arrenquen sols                |
| Schedule | El que la placa fa sola a certes hores: mira [Tasques programades](#tasques-programades) |
| Files    | Pujar, baixar, editar, canviar de nom, copiar, moure i esborrar fitxers                  |
| Wi-Fi    | La connexió actual i les xarxes properes                                                 |
| Settings | `settings.txt`, com a formulari o com a text                                             |
| Update   | Instal·lar un kernel i programes                                                         |
| Backup   | Una còpia del que és teu a la targeta, en un sol fitxer, i recuperar-la                  |
| Console  | El que diu la placa, a mesura que surt; «Screen» mostra una còpia exacta de la seva pantalla, també sense monitor |
| Logs     | Els missatges de cada arrencada: tots, només els problemes o els d'un sol origen         |

També pot reiniciar la placa i apagar-la; per tornar-la a engegar, desendolla-la i endolla-la.

Un kernel nou i una configuració nova queden a prova, com amb `make update`: la placa es reinicia, i
la pàgina els confirma sola si pot tornar a entrar. Si no, la placa torna als anteriors al cap de 3
minuts. Si canvia l'adreça o el port, la pàgina dona l'enllaç nou, on has d'entrar i prémer "Keep".
Els programes que arrenquen sols es desen sense reiniciar.

El que la placa necessita per arrencar es pot llegir però no canviar a "Files": la carpeta `system`,
els fitxers del firmware, `settings.txt`, que es canvia a "Settings", i `crontab.txt`, a "Schedule".

Per moure una cosa a una altra carpeta, prem "Move" al costat, o marca'n unes quantes en una pantalla
ampla i prem "Move" a dalt. Així, un programa de `examples`, o de qualsevol altra carpeta, es
passa a `programs` quan cal.

"Copy" va igual, només amb fitxers, i deixa l'original on era. Si és un de sol, se li pot posar un altre
nom: a la mateixa carpeta, proposa `hello-copy.elf`. La placa fa la còpia sola, sense passar per la
xarxa. Els fitxers que la placa necessita per arrencar també es poden copiar.

Els fitxers de text de fins a 1 MiB s'obren en un editor prement-ne el nom. El codi hi surt en colors:
Rust, C, JavaScript, Python, shell, HTML, CSS, JSON, TOML i YAML, fins a 100 KiB.

Si un programa s'esborra o es mou fora de `programs`, també es treu de la configuració, perquè la placa no
provi d'engegar-lo; si canvia de nom, també hi canvia. Les tasques de "Schedule" s'hi queden, marcades
amb "not on the card".

Si se'n va el corrent just mentre es canvia un nom o es mou una cosa, pot quedar amb tots dos noms.
No es perd res, però revisa la targeta en un ordinador (`fsck.fat` o `chkdsk`) abans d'esborrar-ne
cap.

Els fitxers de més d'1 MiB s'envien i es copien a trossos, amb un nom acabat en `.part` fins que són complets.
Quan s'envien, el registre diu quant ha trigat, i en què s'ha gastat el temps: rebre els trossos,
comprovar-los, escriure'ls a la targeta o esperar el següent. "Cancel" atura la transferència i
esborra el que havia arribat o s'havia copiat; si ja hi havia un fitxer amb aquest nom, es queda com estava. Els més
petits s'envien d'un sol cop: el que s'està enviant arriba, i els següents ja no s'envien.

"Backup" baixa en un sol fitxer ZIP, que qualsevol ordinador pot obrir, el que triïs: la configuració, les
tasques programades, els programes, el que han desat i, si vols, els altres fitxers de la targeta. Per
recuperar-ho, deixa anar el fitxer a la mateixa secció: pots tornar a triar, i el fitxer es comprova
sencer abans de canviar res. El que la targeta té amb els mateixos noms se substitueix, i la resta es
queda. La configuració va al final, a prova si cal. El fitxer porta a dins les contrasenyes i la clau,
sense xifrar: guarda'l en un lloc segur.

Per passar a una altra targeta, fes-la amb `make sdcard`, amb la Wi-Fi i l'usuari i la contrasenya de la
pàgina al seu `settings.txt`. Quan s'obri la pàgina, recupera la còpia. El kernel i el firmware no hi són.

Les mides compten de 1024 en 1024, en KiB i MiB. Un gestor de fitxers que compti de 1000 en 1000
mostra un número més gran per al mateix fitxer: 71,0 MB són 67,7 MiB.

La pàgina forma part del kernel, i no fa servir HTTPS. En lloc d'això, la contrasenya no viatja mai
per la xarxa: el navegador només demostra que la sap, i tots dos extrems en treuen una clau per xifrar
i signar tot el que es demanen i es responen. Després de 5 contrasenyes dolentes des de la mateixa
adreça, ha d'esperar 30 segons, i una sessió s'acaba al cap de 10 minuts sense fer-se servir. Tot i
així:

- Qui enregistri una entrada pot provar contrasenyes al seu ordinador. Tria'n una de llarga.
- Sense HTTPS, el navegador no pot saber si algú de la xarxa ha canviat la pàgina abans d'arribar-hi.
  Fes-la servir només en una xarxa de confiança, i no obris el port a internet.
- Qui tingui la targeta pot llegir la contrasenya, com la de la Wi-Fi.

## Tasques programades

La placa pot engegar i aturar programes, o reiniciar-se, a certes hores. A "Schedule", a la
[pàgina d'administració](#pàgina-dadministració), prem "Add job" i tria quan i què: cada tants minuts o
hores, cada dia, alguns dies de la setmana o un cop al mes. Abans de desar-ho es veuen les properes
vegades. Cada tasca es pot apagar sense treure-la, o fer-la a l'instant per provar-la, i la taula diu com
va anar l'última vegada.

Les tasques són a `crontab.txt`, a l'arrel de la targeta, amb el format del cron de Linux. A "Text" es
pot editar tot el fitxer:

    # minute hour day month weekday  what
    0 8 * * 1-5       start lights on
    0 23 * * *        stop lights
    */15 9-17 * * *   start storage
    # 0 4 * * 0       reboot

Els camps són minut, hora, dia, mes i dia de la setmana. Cadascun pot ser `*`, un número, un interval com
`1-5`, una llista com `1,15`, o passos com `*/15` i `8-20/2`. Els mesos i els dies de la setmana també poden
ser `jan` o `mon`, en anglès, i el diumenge és 0 o 7. Si es trien alhora el dia del mes i el de la setmana,
n'hi ha prou amb un dels dos. També serveixen `@hourly`, `@daily`, `@weekly`, `@monthly` i `@yearly`. Una
línia amb `#` al davant és un comentari o, si sense el `#` seria una tasca, una tasca apagada.

El que es pot fer és:

| Ordre                            | Què fa                                              |
| -------------------------------- | --------------------------------------------------- |
| `start <programa> [arguments]`   | L'engega, si no està ja en marxa                    |
| `stop <programa>`                | L'atura, si està en marxa                           |
| `restart <programa> [arguments]` | L'engega, i abans l'atura si està en marxa          |
| `reboot`                         | Reinicia la placa, si fa 5 minuts que està engegada |

És el mateix que fer-ho a "Programs": un programa que falla es torna a engegar, sense esperar la vegada
següent. Els arguments són un text que el programa rep amb `process::arguments()`.

Les hores són les de la [zona horària](#xarxa) de la placa. Quan s'avança el rellotge, una tasca
d'una hora que aquell dia no existeix es fa just després del canvi; quan s'endarrereix, no es fa dues
vegades. La placa ha de saber l'hora: fins que la xarxa no la hi diu no fa res, i el que s'havia de fer
mentre estava apagada no es fa més tard. Cada tasca feta deixa una línia al [registre](#registre). Hi pot
haver fins a 100 tasques.

## Des de l'ordinador

El mateix es pot fer amb `make`, des de la carpeta del projecte. La clau de `make key`
demostra que ets tu. Les ordres van a `zeroos.local`: si la placa té un altre nom, o l'ordinador no la
troba pel nom, afegeix-hi `BOARD` amb el nom o l'adreça:

    make logs BOARD=192.168.1.50

Per no escriure-ho cada vegada, `export BOARD=192.168.1.50` la deixa triada en aquell terminal. Les
ordres van pel mateix port que la pàgina, encara que no n'hi hagi. Si `admin.port` no és 88, s'ha de
dir: `BOARD=zeroos.local:8080`.

### Actualitzar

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

La targeta té dos kernels, `system/kernel-a.img` i `system/kernel-b.img`, d'1 MiB cadascun.
El nou s'escriu sempre al lloc del que no es fa servir, de manera que la placa pot arrencar
encara que es talli el corrent. Si el kernel nou es penja, el watchdog del xip reinicia la
placa abans de 15 segons amb l'anterior; si no es confirma, la placa hi torna sola al cap de
3 minuts. Si es penja abans d'activar el watchdog, desendolla la placa i torna-la a
endollar.

Només pot actualitzar la placa qui tingui la clau: cada actualització va signada i no es pot
repetir. No va xifrada, però ni el kernel ni els programes tenen res de secret. Com la
contrasenya, la clau la pot llegir qui tingui la targeta. Sense `update.key` al
`settings.txt`, la placa no accepta actualitzacions.

Els programes que ja no són al projecte no s'esborren de la targeta: mira
[Programes de la placa](#programes-de-la-placa). El firmware s'ha de continuar copiant a mà.

### Programes de la placa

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
escriuen els programes és al [registre](#registre), i també es pot veure a mesura que surt:

    make watch

Comença pels últims missatges i continua fins que es prem Ctrl+C, encara que la placa es
reiniciï. Són els de la pantalla: també hi ha els del kernel.

Per esborrar programes de la targeta, quan són aturats:

    make programs REMOVE="led web"

També es treuen de `programs.startup` i dels altres paràmetres. El que han desat s'hi queda: mira
[Fitxers dels programes](#fitxers-dels-programes).

Per reiniciar tota la placa, fes `make restart`.

### Fitxers dels programes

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

### Canviar la configuració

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

## Registre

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
[pàgina d'administració](#pàgina-dadministració), «Console» els mostra a mesura que surten i «Logs», els de cada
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

## Tota la configuració

És al `settings.txt`, a l'arrel de la targeta, amb un paràmetre a cada línia. Les línies que comencen
amb `#` són comentaris. El fitxer es pot canviar a "Settings", a la pàgina d'administració, amb
[`make settings`](#canviar-la-configuració) o a la targeta.

| Paràmetre          | Què és                                               | Si no hi és                   |
| ------------------ | ---------------------------------------------------- | ----------------------------- |
| `wifi.country`     | País, amb dues lletres, com `ES`                     | Obligatori                    |
| `wifi.ssid`        | Nom de la xarxa Wi-Fi                                | Obligatori                    |
| `wifi.password`    | La seva contrasenya                                  | Obligatori                    |
| `net.hostname`     | Nom a la xarxa, sense `.local`                       | `zeroos`                      |
| `net.address`      | Adreça IP fixa, com `192.168.1.50/24`                | La dona el router             |
| `net.gateway`      | El router, amb una adreça fixa                       | Només arriba a la seva xarxa  |
| `net.dns`          | Servidor de noms, amb una adreça fixa                | El router                     |
| `time.ntp`         | Servidor de l'hora                                   | `pool.ntp.org`                |
| `time.zone`        | Zona horària, com `Europe/Madrid`                    | La del país, o UTC            |
| `programs.startup` | Programes que s'engeguen amb la placa, en ordre      | Tots els de `programs`        |
| `programs.network` | Quins esperen la xarxa per arrencar                  | No n'espera cap               |
| `programs.time`    | Quins esperen la data i l'hora per arrencar          | No n'espera cap               |
| `programs.delay`   | Segons després de l'anterior, com `web:5`            | Sense retard                  |
| `update.key`       | Clau de l'ordinador                                  | Res no va des de l'ordinador  |
| `admin.user`       | Usuari de la pàgina d'administració                  | No hi ha pàgina               |
| `admin.password`   | La seva contrasenya, de 8 a 64 caràcters             | No hi ha pàgina               |
| `admin.port`       | Port de la pàgina i de l'ordinador                   | 88                            |
| `serial.colors`    | `yes`: colors al port sèrie                          | `no`                          |

`admin.user` i `admin.password` van junts: amb només un dels dos, la configuració no és vàlida.

## Xarxa

El kernel identifica el xip, n'engega el firmware i en mostra la versió i l'adreça MAC.
Després es connecta a la xarxa que digui el fitxer `settings.txt` de l'arrel de la microSD, i
s'hi torna a connectar si es talla.

El país (`wifi.country`) decideix els canals i la potència amb què pot emetre. La
contrasenya queda **sense xifrar**: la pot llegir qui tingui la targeta, però no els
programes. Si pots, fes servir una xarxa de convidats.

Si no hi ha `settings.txt`, o no troba la xarxa, fa una llista de les xarxes de 2,4 GHz que
troba, de més forta a més fluixa. Per buscar-les només escolta: no emet res.

La xarxa ha d'acceptar WPA2 amb contrasenya (WPA2 o WPA2/3) i xifratge AES. No funciona
amb les que són només WPA3, les obertes ni les de nom ocult.

### Nom i adreça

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
en canvi, no busca aquests noms: els programes que es connecten a un altre aparell de la xarxa en necessiten
l'adreça.

La placa només respon al port de la [pàgina d'administració](#pàgina-dadministració), el 88, i als que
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

L'hora no va xifrada: no serveix per a res que depengui que sigui segura. Les regles de les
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

## Compilar i provar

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
| `make timezones` | Actualitza les regles de les zones horàries                                |
| `make clean`     | Esborra tot el compilat, també `build/sdcard` amb la teva configuració     |

`make qemu` crea una targeta de prova, `build/sd.img`, i per això necessita `sfdisk`, `mkfs.fat`
(paquet dosfstools) i `mcopy` (paquet mtools). Sense escriptori, afegeix-hi `QEMU_DISPLAY=none`.
L'emulador no té el xip Wi-Fi, i hi surt `the chip does not answer`: allà no hi ha xarxa.

`make test` necessita el mateix, i triga menys d'un minut. Primer prova a l'ordinador les parts del
kernel que hi poden funcionar: dates, tasques programades, configuració, xifratge, actualitzacions, la
targeta (també amb talls de corrent i targetes malmeses) i la xarxa, amb dues plaques unides per un
cable que perd dades. Després engega el kernel sencer a l'emulador: amb programes que fallen, amb una
configuració equivocada i sense targeta. Per fer només algunes proves: `make test ONLY=card`.

## El kernel per dins

Arrenca directament sobre el maquinari, sense cap altre sistema a sota, i no fa servir cap crate extern.

### Fitxers del codi

**Arrencada**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/boot.s`       | Entrada de tots els nuclis, EL2→EL1, pila, .bss, vectors      |
| `src/main.rs`      | `kernel_main`, les tasques, excepcions i panics               |
| `src/smp.rs`       | Arrencada i aturada dels nuclis 1-3                           |
| `linker.ld`        | Mapa de memòria (kernel a 0x80000)                            |

**Memòria i tasques**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/mmu.rs`       | Taules de pàgines, permisos i caches                          |
| `src/heap.rs`      | Memòria dinàmica                                              |
| `src/sched.rs`     | Planificador de tasques                                       |
| `src/lock.rs`      | Exclusió mútua entre nuclis i entre tasques                   |
| `src/irq.rs`       | Controladors d'interrupcions i despatx                        |
| `src/timer.rs`     | Interrupció periòdica, esperes i temps d'engegada             |

**Programes**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/process.rs`   | Execució de programes i crides al kernel                      |
| `src/programs.rs`  | Engegar i aturar els programes                                |
| `src/space.rs`     | Memòria que veu cada programa                                 |
| `src/elf.rs`       | Lectura d'executables ELF                                     |
| `src/data.rs`      | El que poden fer els programes amb la targeta                 |
| `programs/`        | Els programes i la seva biblioteca                            |
| `examples/`        | Programes d'exemple                                           |
| `tests/`           | Proves del kernel: "make test"                                |

**Targeta microSD**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/sd.rs`        | Lectura i escriptura de blocs de la microSD                   |
| `src/sdhost.rs`    | Controlador de la microSD                                     |
| `src/fat.rs`       | Lectura i substitució de fitxers en FAT32                     |
| `src/fat/write.rs` | Crear fitxers FAT32, canviar-ne la mida i esborrar-los        |

**Xarxa**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/chip.rs`      | Identificació i arrencada del xip Wi-Fi                       |
| `src/emmc.rs`      | Controlador del xip Wi-Fi                                     |
| `src/sdio.rs`      | Comunicació amb dispositius SDIO                              |
| `src/wifi.rs`      | Ordres al firmware del xip Wi-Fi                              |
| `src/scan.rs`      | Lectura de les xarxes Wi-Fi trobades                          |
| `src/wpa.rs`       | Negociació de claus amb la xarxa Wi-Fi (WPA2)                 |
| `src/link.rs`      | Estat de la connexió Wi-Fi i cerques de xarxes                |
| `src/net.rs`       | Xarxa: ARP, IPv4 i resposta als pings                         |
| `src/dhcp.rs`      | Petició i renovació de l'adreça IP                            |
| `src/mdns.rs`      | Nom de la placa a la xarxa local, `zeroos.local`              |
| `src/dns.rs`       | Cerca de l'adreça d'un nom d'internet                         |
| `src/tcp.rs`       | Connexions TCP                                                |
| `src/socket.rs`    | Connexions de xarxa dels programes                            |
| `src/crypto.rs`    | SHA-1, SHA-256, HMAC, PBKDF2 i AES                            |
| `src/random.rs`    | Generador de números a l'atzar del xip                        |

**Configuració i hora**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/settings.rs`  | Lectura de `settings.txt`                                     |
| `src/settings/`    | Les línies de `settings.txt`, també per a l'ordinador         |
| `src/clock.rs`     | Data i hora                                                   |
| `src/ntp.rs`       | Petició de l'hora a un servidor d'internet                    |
| `src/zone.rs`      | Zones horàries i horari d'estiu                               |
| `src/cron.rs`      | El que es fa a certes hores                                   |
| `src/cron/`        | Quan toca, com a `crontab.txt`                                |
| `src/timezones.txt` | Regles de les zones horàries                                  |

**Administració**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/admin.rs`     | Port per administrar la placa: la pàgina i l'ordinador        |
| `src/admin/`       | El que poden demanar la pàgina i l'ordinador, i els fitxers   |
| `src/admin/app/`   | Codi de la pàgina, un fitxer per a cada secció                |
| `src/update.rs`    | Signatura i xifratge de les actualitzacions                   |
| `src/trial.rs`     | Prova d'un altre kernel o d'una altra configuració            |
| `tools/board.rs`   | Ordinador: actualitzacions, configuració, programes, registre |

**Missatges i errors**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/console.rs`   | Missatges amb el seu nivell, a la pantalla, la UART i el registre |
| `src/log.rs`       | Registre a la microSD, en diversos fitxers                    |
| `src/screen.rs`    | Pantalla de text per HDMI                                     |
| `src/uart.rs`      | Port sèrie PL011                                              |
| `src/fatal.rs`     | Desar els errors que aturen el kernel, i reiniciar            |
| `src/hang.rs`      | Adonar-se que el kernel s'ha penjat                           |
| `src/restart.rs`   | Reinici de la placa i el seu watchdog                         |

**Pins i xip**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/gpio.rs`      | Pins i LED                                                    |
| `src/pins.rs`      | Pins del connector per als programes                          |
| `src/i2c.rs`       | Aparells I2C per als programes                                |
| `src/mailbox.rs`   | Peticions al firmware de la GPU                               |
| `src/mmio.rs`      | Accés als registres del xip                                   |
| `sd/config.txt`    | Configuració del firmware                                     |

La MMU fa un mapa d'identitat: codi només executable, constants només de lectura i
dades no executables. L'adreça 0 i la pàgina de sota la pila no estan mapejades,
de manera que els punters nuls i els desbordaments de pila donen una excepció.

Un error fatal del kernel en qualsevol nucli atura els altres i, al cap de 10 segons,
reinicia la placa (vegeu [Registre](#registre)). Un error d'un programa només atura el
programa.

### Tasques

    let nom = String::from("món");
    let creada = sched::spawn("salutacio", move || {
        for _ in 0..3 {
            println!("hola, {nom}");
            sched::sleep_ms(100);
        }
    });

Una tasca acaba quan la funció retorna, i llavors se n'allibera la memòria. No hi ha
cap límit fix: cadascuna gasta 16 KiB de pila, i `spawn` retorna `false` si no n'hi ha
prou. Es reparteixen entre els quatre nuclis, i el timer els treu el torn cada 10 ms
si no el cedeixen abans amb `sched::sleep_ms` o `sched::yield_now`.

Com que una tasca es pot interrompre i continuar en un altre nucli en qualsevol
moment, les dades compartides s'han de protegir:

- Amb atòmics o `Lock`, si l'operació és curta. Dins de `Lock::with` no es pot dormir
  ni cedir el torn.
- Amb `Mutex`, si és llarga. Qui espera dorm, i només serveix des de tasques.

### Memòria dinàmica

`Box`, `Vec`, `String`, `format!` i la resta del crate `alloc` funcionen des de
qualsevol tasca i nucli:

    use alloc::{format, vec::Vec};

Fa servir tota la RAM lliure a partir dels 2 MiB. Cada petició ocupa una potència de
dos, de 32 bytes a 128 MiB: demanar 5 KiB en gasta 8. Si no hi ha prou memòria, el
kernel s'atura amb un error; per evitar-ho hi ha `Vec::try_reserve`.

La memòria que es comparteixi amb la GPU o el DMA (que no veuen les caches de
l'ARM) s'haurà de netejar o invalidar explícitament.

### Fitxers de la microSD

    for entrada in fat::list("/")? {
        println!("{} ({} bytes)", entrada.name, entrada.size);
    }
    let dades: Vec<u8> = fat::read("/carpeta/fitxer.txt")?;

Fa servir la primera partició FAT32, admet noms llargs i no distingeix majúscules de
minúscules. Cal cridar abans `fat::mount`, i tot plegat només funciona des de tasques.
`read` carrega el fitxer sencer a la memòria; per llegir-lo a trossos hi ha `fat::open`.

Hi ha diverses maneres d'escriure. `fat::replace` substitueix el contingut d'un fitxer per
un altre d'exactament la mateixa mida, sense tocar l'estructura del sistema de fitxers.
`fat::write` crea un fitxer, o el substitueix per un altre de qualsevol mida: el contingut
nou s'escriu en espai lliure i només després ocupa el lloc de l'antic, de manera que, si es
talla el corrent, sempre hi ha un fitxer sencer, l'antic o el nou. `fat::append` allarga un
fitxer, `fat::remove` l'esborra i `fat::create_directory` crea una carpeta. Totes comproven el
que escriuen. Un fitxer obert ja no es pot llegir quan se substitueix o s'esborra.

Els programes només poden escriure a la seva carpeta, dins de `data`, i no ho poden llegir tot:
com que poden fer servir la xarxa, el kernel no els deixa obrir el que han desat els altres
programes, ni res que pugui revelar la contrasenya de la Wi-Fi o la clau de les actualitzacions.
És a dir, la carpeta `system`, els fitxers i les carpetes que comencen amb un
punt (com la paperera que alguns ordinadors deixen a la targeta) i els fitxers que es diuen
`settings.txt` o `wifi.txt`, a qualsevol carpeta. Si deses a la targeta una còpia de la
configuració amb un altre nom, els programes la podran llegir.

## Llicència

ZeroOS té la [llicència MIT](LICENSE): tothom el pot fer servir, modificar i compartir, també en productes comercials,
mentre s'hi mantinguin l'avís de copyright i la llicència. Es dona sense cap garantia.

Aquestes parts són fetes per altres, i tenen les seves pròpies llicències:

- La font de la pantalla és [Spleen](https://github.com/fcambus/spleen) 8x16 2.3.0, de Frederic Cambus,
  amb llicència BSD de 2 clàusules (vegeu `font/LICENSE`).
- El firmware de la placa i el del xip Wi-Fi, que baixa `make sdcard`, són de Raspberry Pi i de
  Broadcom. No formen part d'aquest projecte.
