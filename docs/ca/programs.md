# Programes

[ZeroOS](../../README.ca.md) · [English](../en/programs.md) · **Català** · [Español](../es/programs.md)

En arrencar, el kernel engega els programes de la carpeta `programs` de la microSD:
els fitxers acabats en `.elf`, i els que són [en Lua](#en-lua). Per triar-los, posa'n els noms al `settings.txt`:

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

## Què pot fer servir cadascun

Els programes poden fer servir la xarxa, els pins i gairebé tota la targeta. Abans d'engegar-ne un que hagi
fet algú altre, se li pot treure el que no necessita, a "Programs" de la pàgina d'administració o a la
configuració:

    programs.no-network=lamp
    programs.no-pins=lamp,web
    programs.no-files=lamp

- **Xarxa**: connexions, ports i buscar noms. Encara pot saber la data i l'hora.
- **Pins**: també el que hi ha connectat, com els aparells I2C i SPI, i el LED de la placa.
- **Fitxers dels altres**: només té la seva carpeta. No pot fer servir `/tmp` ni `/shared`, llegir la resta de la
  targeta ni engegar-ne altres programes.

El que s'ha tret dona `Error::Forbidden`. Els programes que engegui tampoc no ho poden fer servir, encara que
puguin quan arrenquen sols. Cada canvi compta a partir del proper cop que s'engegui el programa: per aturar el
que fa ara, reinicia'l. Si un programa s'esborra de la targeta, els seus límits s'obliden.

La configuració, `system` i el que han desat els altres programes no ho pot llegir cap programa.

## En Lua

Un fitxer acabat en `.lua`, que no es compila, també pot ser un programa, com ara `programs/lamp.lua`. L'executa un
altre programa, l'intèrpret de [zeroos-lua](https://github.com/jncss/zeroos-lua/blob/main/README.ca.md), que ha de ser a
`programs/lua.elf`: si no hi és, el kernel diu que falta. El seu README explica com posar-lo a la placa i què
poden fer els programes. Fora
d'això, és com els altres: `lamp` té el seu nom a la configuració, a l'horari i al registre, la seva carpeta,
`/data/lamp`, i el que se li pot treure. El seu propi fitxer sempre el pot llegir.

No hi pot haver dos programes amb el mateix nom: si a la targeta hi ha `lamp.elf` i `lamp.lua`, el segon no es fa
servir, i el kernel n'avisa. El nom d'un fitxer `.lua` només pot tenir lletres, xifres, `-` i `_`.

Si té uns quants fitxers, pot tenir una carpeta pròpia, amb el nom del programa: s'executa `programs/garden/main.lua`, i
`require "pump"` carrega `programs/garden/pump.lua`. El programa pot llegir tot el que hi ha, però no canviar-ho: el que desa
va a `/data/garden`. Quan se n'envia una versió nova, substitueix la vella un cop és completa, de manera que un tall de
corrent en deixa una o l'altra.

## Escriure'n

Una targeta nova no té cap programa a `programs`. A `examples` n'hi ha un de breu per a cada cosa que poden
fer els programes:

| Exemple     | Què ensenya                                                           |
|-------------|-----------------------------------------------------------------------|
| `hello`     | El programa més petit: escriu "Hello, world!"                         |
| `time`      | La data i l'hora, i mesurar quant triga una cosa                      |
| `memory`    | La memòria dinàmica: llistes i textos                                 |
| `storage`   | Desar fitxers, i comptar quantes vegades s'ha engegat                 |
| `records`   | Canviar trossos d'un fitxer, per torns amb altres programes           |
| `database`  | Desar registres en una base de dades, i buscar-los                    |
| `processes` | Engegar altres programes i esperar-ne el resultat                     |
| `client`    | Connectar-se a un servidor d'internet, `example.com`                  |
| `https`     | Demanar una cosa a un servidor amb una connexió xifrada               |
| `server`    | Rebre connexions, al port 8081                                        |
| `chat`      | Moltes connexions alhora: un xat, al port 8082                        |
| `web`       | Una pàgina web amb un botó, al port 8080                              |
| `mqtt`      | La placa a Home Assistant, amb un interruptor per al LED verd         |
| `blink`     | El LED verd de la placa: hi fa pampallugues                           |
| `led`       | Sortides: fa pampallugues amb un LED, al GPIO 17                      |
| `pwm`       | PWM: regula la llum d'un LED, al GPIO 18                              |
| `button`    | Entrades: avisa quan es prem un botó, al GPIO 27                      |
| `i2c`       | I2C: busca els aparells connectats                                    |
| `spi`       | SPI: comprova el bus, amb un fil entre els GPIO 10 i 9                |

A la targeta, els exemples són a la carpeta `examples`, on no s'engeguen. Els fonts, com
`web.rs`, són a `examples/src`, i es poden llegir a "Files" de la
[pàgina d'administració](administration.md). Per fer servir un exemple, mou des d'allà el seu
fitxer `.elf` a `programs`. `make` també els deixa a `build/examples`, i els pot posar amb els programes, a la targeta o a una placa:

    make sdcard EXAMPLES="web led"
    make update EXAMPLES=web

La manera més fàcil de fer-ne un de nou és en una carpeta pròpia, amb VSCode: vegeu
[Programes propis](projects.md). També es pot fer dins d'aquest projecte: copia `hello.rs`, o un altre
exemple, de `examples/src/bin` a `programs/src/bin`, amb un nom propi:

    #![no_std]
    #![no_main]

    use programs::println;

    programs::program!(main);

    fn main() {
        println!("Hello, world!");
    }

`make sdcard` el compila i el deixa a `build/sdcard/programs`. Perquè l'editor no hi
marqui errors falsos, afegeix-lo també a `programs/Cargo.toml`, com hi ha els exemples al seu.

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
`/data/hello`. El kernel la crea quan cal. Els altres no la
poden llegir. Si es talla el corrent, cada fitxer queda com era abans o després del canvi, mai a
mitges. Els noms poden tenir lletres sense accents, xifres, `-`, `_` i `.`, però no poden començar
ni acabar amb un punt.

Cada programa pot tenir 256 fitxers i 64 MiB. Les dates dels fitxers són de 1980 fins que la placa
sap l'hora. Escriure desgasta la targeta: en lloc de desar cada mesura, ajunta'n unes quantes i
desa-les un cop per minut, per exemple.

El que no cal conservar, o és per a un altre programa, va a `/tmp`:

    file::write("/tmp/foto.jpg", foto)?;

Tots els programes poden llegir, canviar i esborrar el que hi ha,
així que no és lloc per a contrasenyes. Es buida cada vegada que arrenca la placa, també quan es reinicia
sola. Entre tots els programes hi poden tenir 256 fitxers i 64 MiB, sense carpetes. També és a
la targeta: escriure-hi també la desgasta.

El que és per a les persones va a `/shared`. S'hi queda, i pot tenir carpetes a dins:

    file::create_directory("/shared/mesures")?;     // true, o false si ja hi era
    file::append("/shared/mesures/2027.csv", linia)?;
    file::rename("/shared/nou.csv", "/shared/vell.csv")?;   // substitueix el que hi havia
    let info = file::info("/shared/vell.csv")?;     // info.size, info.date, info.is_directory
    file::remove_directory("/shared/buida")?;
    let bytes = file::free_space()?;                // el que encara hi cap

Tots els programes també poden llegir, canviar i esborrar el que hi ha, amb qualsevol nom que la targeta
permeti. No té cap més límit que l'espai de la targeta, de la qual es reserven 16 MiB per a la resta. Es veu a
"Files", a la pàgina d'administració, i amb [webdavd](https://github.com/jncss/zeroos-services) els ordinadors
de la xarxa l'obren com una carpeta més. `rename` també serveix per als fitxers del programa i per als de
`/tmp`. Un programa no pot escriure enlloc més.

Per canviar un tros d'un fitxer gran sense tornar a escriure la resta:

    use programs::file::Editable;

    let mut file = Editable::open("/shared/records.bin")?;      // o el crea
    let count = file.read_at(4096, &mut record)?;   // des d'una posició
    file.write_at(4096, record)?;                   // a sobre del que hi ha, o al final
    file.set_size(8192)?;                           // més curt, o més llarg amb zeros

Serveix on el programa pot escriure, i els límits són els mateixos. Quan `write_at` torna, ja és a la targeta. Si
se'n va el corrent abans, el que s'afegeix al final hi serà sencer o no hi serà, però el que s'escriu a sobre d'una
altra cosa pot quedar a mitges, en blocs de 512 bytes: qui ho necessiti tot o res ho ha d'escriure primer en un altre
lloc. Si algú substitueix o esborra el fitxer, a partir de llavors l'error és `NotFound`.

Diversos programes poden tenir obert el mateix fitxer, i cadascun veu de seguida el que fan els altres. Perquè no
es destorbin, poden fer torns:

    let file = file.lock_to_write(10_000)?;         // espera 10 s com a molt, o Error::Timeout

Fins que aquest `file` s'allibera, o el programa s'acaba pel motiu que sigui, no el té ningú més dels que el demanen.
Amb `lock_to_read` en poden llegir molts alhora, i no hi escriu ningú. No atura els que no el demanen.

Per a dades que s'han de buscar, un fitxer pot ser una base de dades, amb taules fetes de structs: mira
[Bases de dades](databases.md).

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
després de `net::wait`. Res d'això no va xifrat: el que s'envia es pot veure pel camí.

Els programes de la mateixa placa també es poden connectar entre ells, amb l'adreça `localhost` o el nom de
la placa: el que s'envien no surt per la Wi-Fi, però la placa hi ha d'estar connectada.

Per a les adreces `https`, que són les de gairebé tots els serveis d'internet, i també per a les `http`:

    use programs::http::Request;

    let resposta = Request::get("https://example.com/data?day=1").send()?;
    println!("{}: {}", resposta.status, resposta.text());      // 200 si tot ha anat bé
    let resposta = Request::post("https://example.com/new", b"{}")
        .header("Content-Type", "application/json")
        .send()?;

Les redireccions no se segueixen: amb un estat com 301, l'adreça nova és a
`resposta.header("Location")`. Per a tot el que vagi xifrat i no sigui la web hi ha `tls::Connection`,
que es fa servir com la de `net`; i `random::bytes` dona números aleatoris que serveixen per a claus.

El servidor ha de demostrar qui és, amb un certificat per a aquell nom signat per una de les autoritats en
què confien els navegadors. Si no ho fa, l'error és `Error::Untrusted` i la petició no s'envia. També passa amb
els aparells de casa que se signen ells mateixos el certificat. Tingues en compte que:

- És TLS 1.3, que és del 2018. Els servidors que només tenen versions anteriors donen `Error::Refused`. Per a
  alguns dels que tenen TLS 1.2, posa `request.is_older = true`: només per a aquell servidor, i si no hi ha més remei.
- Es comproven les dates dels certificats, i per això la placa ha de saber l'hora: l'espera mig minut. Com que
  l'hora arriba sense xifrar, algú pel camí la podria canviar, i fer passar per bo un certificat caducat.
- No comprova si un certificat s'ha anul·lat abans de la seva data.
- S'ha escrit per a aquest projecte i s'ha comparat amb altres implementacions, però no l'ha revisat cap
  expert. No hi confiïs res que fos greu perdre.
- La llista d'autoritats va dins de cada programa, i ocupa 70 KiB. Per posar-la al dia, fes
  `make authorities` i torna a compilar els programes.

Per als protocols que xifren d'alguna altra manera, `programs::crypto` té les peces: SHA-2, HMAC, X25519,
Ed25519, P-256, ML-KEM, ChaCha20-Poly1305 i AES. Ajuntar-les bé és difícil: fes-les servir només si no hi ha res més
que serveixi.

Els programes també poden ser servidors:

    use programs::net::Listener;

    let listener = Listener::open(8080)?;           // menys de 49152, i no el de la pàgina
    let mut connection = listener.accept()?;        // espera que algú es connecti
    let (address, port) = connection.remote()?;

El port continua obert quan la Wi-Fi es perd i torna, i queda lliure quan el programa acaba. Fins a
32 connexions poden esperar que les acceptin; les següents ho han de tornar a provar.

Així, cadascuna espera que acabi l'anterior. Per atendre'n moltes alhora, fins a 50, hi ha `Server`:

    use programs::server::{Event, Server};

    let mut server = Server::open(1234)?;
    loop {
        match server.next(1000)? {                  // espera que passi alguna cosa, 1 s com a màxim
            Some(Event::Connected(client)) => server.send(client, "Hola\n"),
            Some(Event::Received(client, data)) => server.send(client, data),
            Some(Event::Left(_)) | None => {}
        }
    }

Aquí ningú no atura els altres: `send` no espera, i el que un client encara no ha agafat s'envia en
les crides següents a `next`. El que envia un client pot arribar en diverses parts, o diversos
missatges junts, i el programa ha de buscar on acaba cadascun: l'exemple `chat` ho fa amb línies. Un
client que no llegeix es desconnecta quan ja té 256 KiB esperant-lo; `waiting` diu quants n'hi ha,
per a qui vulgui enviar-ne menys. `disconnect`, `clients` i `address` desconnecten un client, els
llisten i diuen d'on ve cadascun.

Per a qualsevol altra cosa, com atendre clients i una connexió amb un altre servidor en el mateix
programa, `net::wait_any` espera unes quantes connexions i ports, i diu què es pot fer amb cadascun;
`send_some` envia només el que hi cap sense esperar; i `Connection::start` comença una connexió sense
esperar que l'altra banda respongui: `wait_any` diu quan s'hi pot enviar alguna cosa.

Un servidor també pot tenir un nom propi, perquè la gent no n'hagi de recordar el port ni el dels
altres: amb `net::Name`, la placa també respon a aquell nom a la xarxa local mentre el programa el
conserva.

    use programs::net::Name;

    let name = Name::open("lamp")?;                 // http://lamp.local

Si ja el té un altre aparell, el registre ho diu, i es torna a provar cada minut.

Per a pàgines web, la biblioteca ja ho fa:

    use programs::web::{Answer, Server};

    let mut server = Server::open(8080)?;
    loop {
        server.attend(1000, |request| match (request.method, request.path) {
            ("GET", "/") => Answer::page("<h1>Hola</h1>".into()),
            _ => Answer::not_found(),
        })?;
    }

Tingues en compte que qualsevol de la xarxa es pot connectar a un servidor.

Un servidor també pot xifrar, perquè els navegadors l'obrin amb `https`. `tls::server` no toca la xarxa: agafa el que
arriba, i deixa a `outgoing` el que s'ha d'enviar. Per això serveix tant amb `Connection` com amb `Server`:

    use programs::{crypto::p256::PrivateKey, random};
    use programs::tls::{issuer::Authority, server::Session};

    let key = PrivateKey::from_bytes(&random::bytes()?).ok_or(Error::Invalid)?;
    let authority = Authority::new(key, "Casa meva", &["local"], now); // segons des del 1970
    let identity = authority.issue(other_key, &["home.local"], now).ok_or(Error::Invalid)?;

    let mut session = Session::new(vec![Rc::new(identity)], [random::bytes()?, random::bytes()?]);
    let text = session.receive(&arrived)?;          // el que diu el visitant, si hi ha alguna cosa
    session.send(b"hello");                         // quan session.is_ready()
    connection.send(&session.outgoing)?;            // també després de receive, o si falla
    session.outgoing.clear();

Als navegadors se'ls ha de donar `authority.certificate()` un sol cop, i l'autoritat s'ha de guardar: la seva `key()` a
`/data`, on cap altre programa no la pot llegir. Només pot donar certificats per a noms amb les terminacions amb què es
va crear. Per als d'una autoritat que tothom coneix, com Let's Encrypt, hi ha `issuer::request` i `Identity::from_pem`.
Per xifrar una pàgina web que ja existeix, el [proxyd](https://github.com/jncss/zeroos-services) ho fa tot sense
escriure res.

Per enviar mesures a Home Assistant i sistemes semblants, i rebre'n ordres, hi ha MQTT. Cal un
servidor a la xarxa, com Mosquitto:

    use programs::mqtt::{Client, Options};

    let mut client = Client::open(&Options {
        user: "me",
        password: "...",
        ..Options::new("192.168.1.10", "kitchen")   // el servidor, i un nom per al programa
    })?;
    client.publish("kitchen/temperature", "21.5")?; // per a qui hi estigui subscrit ara
    client.retain("kitchen/light", "ON")?;          // el servidor el guarda per als que vinguin després
    client.subscribe("kitchen/light/set")?;
    while let Some(message) = client.receive(1000)? { /* message.topic, message.text() */ }

Posa l'adreça del servidor: els noms acabats en `.local` no es busquen, tret del de la mateixa
placa. Cada programa necessita un nom
diferent, o el servidor tanca la connexió de l'altre. Aquí `receive` espera 1000 ms, i també fa saber al
servidor que el programa encara hi és: fes-lo servir en lloc de `sleep_ms`, perquè no passi més d'un
minut sense cridar-lo. Amb `farewell`, el servidor publica un missatge si el programa falla o es
desendolla la placa. Els missatges s'envien sense confirmació (QoS 0): els que són de camí quan es perd la
connexió poden no arribar. Després d'un error cal obrir una connexió nova: el més fàcil és deixar que el
programa acabi amb l'error, i el kernel el torna a engegar. **Res no va xifrat, ni la contrasenya**: només és
per a una xarxa de confiança.

L'exemple `mqtt` ho ensenya tot. El primer cop crea `/data/mqtt/mqtt.txt`: escriu-hi l'adreça del servidor,
l'usuari i la contrasenya, a "Files" de la pàgina, i torna'l a engegar. Home Assistant, amb la
integració MQTT, mostra llavors la placa tot sol. Cada placa necessita un `name` diferent.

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

Per regular la llum d'un LED o moure un servo, el xip pot fer pujar i baixar un pin tot sol (PWM), molt
més de pressa i amb més precisió que un programa:

    use programs::pin::Pwm;

    let mut led = Pwm::open(18, 1000)?;             // GPIO 18, 1000 vegades per segon
    led.set_percent(25)?;
    let mut servo = Pwm::open(13, 50)?;             // un servo: 50 vegades per segon
    servo.set_pulse_us(1500)?;                      // 1,5 ms cada vegada: al mig

Només ho poden fer els GPIO 12, 13, 18 i 19, i dos com a màxim: el 12 i el 18 comparteixen un canal, i el
13 i el 19 també. Comença a nivell baix, i va d'1 a 100.000 vegades per segon. Un servo necessita una
alimentació pròpia de 5 V, amb el GND unit al de la placa: al pin només hi va el senyal.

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

Moltes pantalles i els sensors més ràpids fan servir SPI:

    use programs::spi::Device;

    let mut sensor = Device::open(0, 1_000_000, 0)?; // aparell 0, a 1 MHz, mode 0
    let mut value = [0; 2];
    sensor.write_read(&[0x80], &mut value)?;        // envia 0x80, i llegeix la resposta
    sensor.write(&[1, 0x60])?;                      // només envia
    sensor.transfer(&mut data)?;                    // envia i rep alhora

MOSI va al GPIO 10, MISO al GPIO 9 i SCLK al GPIO 11. El fil que tria l'aparell (CS o CE) va al GPIO 8 per a
l'aparell 0, o al GPIO 7 per a l'aparell 1. Han de funcionar a 3,3 V. La velocitat, de 100 kHz a 50 MHz, i el
mode, de 0 a 3, són a la documentació de l'aparell. Cadascun només és d'un programa alhora, i mentre n'hi
ha un d'obert aquests pins no es poden fer servir per a res més. En cada transferència hi caben fins a
4096 bytes: la imatge d'una pantalla s'ha d'enviar a trossos. Amb SPI res no diu si l'aparell hi és: si no hi
és, el que es llegeix no vol dir res.

Tot això es fa amb crides al kernel, descrites a `programs/src/abi.rs`. Els límits són:

- 255 programes en marxa, i 64 fitxers, carpetes, programes, connexions, ports, noms,
  pins o aparells I2C o SPI oberts per cadascun. Entre tots, 128 connexions.
- 64 KiB de pila per programa.
- Tota la memòria lliure menys 32 MiB, que queden reservats per al kernel. Cada zona fa
  com a molt 128 MiB, i ocupa una potència de dos.
- `f32` i `f64` funcionen, però calculats per programa: no es poden fer servir els
  registres de coma flotant.
