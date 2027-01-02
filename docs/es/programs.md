# Programas

[ZeroOS](../../README.es.md) · [English](../en/programs.md) · [Català](../ca/programs.md) · **Español**

Al arrancar, el kernel pone en marcha los programas de la carpeta `programs` de la microSD:
los archivos acabados en `.elf`, y los que están [en Lua](#en-lua). Para elegirlos, pon sus nombres en `settings.txt`:

    programs.startup=hello,web

Arrancan uno detrás de otro, en este orden, y después funcionan todos a la vez. Sin esta línea, arrancan
todos, tal como están en la tarjeta; sin nada después del `=`, ninguno. Se ejecutan en modo
usuario (EL0): cada uno solo ve su memoria, y el kernel lo detiene si intenta hacer algo
más. Si un programa falla (el kernel lo detiene, o acaba con un código distinto de 0), el kernel
lo vuelve a arrancar: al cabo de 1 segundo, luego de 2, de 4, y así hasta 5 minutos, o de 1
segundo otra vez si había funcionado un minuto. Los que arranca otro programa son cosa suya.

Los programas arrancan unos segundos antes de que haya red. Cada uno también puede esperar a que la placa
tenga dirección, a que sepa la fecha y la hora, o a ambas cosas, y después unos segundos más (hasta 3600)
desde que ha arrancado el anterior. El orden y todo esto se cambian en "Programs", en la página de
administración, o en la configuración:

    programs.network=web,client
    programs.time=client
    programs.delay=web:5

Mientras un programa espera a la red o a la hora, los de detrás pasan; mientras espera su retardo, también
esperan. La hora viene de internet, justo después de la red: si no hay, un programa que
espera la hora no arranca, si no se reinicia a mano.

## Qué puede usar cada uno

Los programas pueden usar la red, los pines y casi toda la tarjeta. Antes de arrancar uno hecho por otros, se
le puede quitar lo que no necesita, en "Programs" de la página de administración o en la configuración:

    programs.no-network=lamp
    programs.no-pins=lamp,web
    programs.no-files=lamp

- **Red**: conexiones, puertos y buscar nombres. Todavía puede saber la fecha y la hora.
- **Pines**: también lo que hay conectado, como los aparatos I2C y SPI, y el LED de la placa.
- **Archivos de los demás**: solo tiene su carpeta. No puede usar `/tmp` ni `/shared`, leer el resto de la tarjeta
  ni arrancar otros programas de ella.

Lo que se ha quitado da `Error::Forbidden`. Los programas que arranque tampoco pueden usarlo, aunque puedan
cuando arrancan solos. Cada cambio cuenta a partir de la próxima vez que arranque el programa: para detener lo
que hace ahora, reinícialo. Si un programa se borra de la tarjeta, sus límites se olvidan.

La configuración, `system` y lo que han guardado los demás programas no lo puede leer ningún programa.

## En Lua

Un archivo acabado en `.lua`, que no se compila, también puede ser un programa, como `programs/lamp.lua`. Lo ejecuta
otro programa, el intérprete de [zeroos-lua](https://github.com/jncss/zeroos-lua/blob/main/README.es.md), que tiene que estar en
`programs/lua.elf`: si no está, el kernel dice que falta. Allí también dice cómo ponerlo en la placa y qué pueden hacer los programas.
Aparte de eso, es como los demás: `lamp` tiene su nombre en la configuración, en el horario y en el registro, su
carpeta, `/data/lamp`, y lo que se le puede quitar. Su propio archivo siempre lo puede leer.

No puede haber dos programas con el mismo nombre: si en la tarjeta están `lamp.elf` y `lamp.lua`, el segundo no se usa,
y el kernel avisa. El nombre de un archivo `.lua` solo puede tener letras, cifras, `-` y `_`.

Si tiene varios archivos, puede tener una carpeta propia, con el nombre del programa: se ejecuta `programs/garden/main.lua`, y
`require "pump"` carga `programs/garden/pump.lua`. El programa puede leer todo lo que hay, pero no cambiarlo: lo que guarda va
a `/data/garden`. Cuando se envía una versión nueva, sustituye a la vieja una vez está completa, de modo que un corte de
corriente deja una o la otra.

## Escribirlos

Una tarjeta nueva no tiene ningún programa en `programs`. En `examples` hay uno breve para cada cosa que
pueden hacer los programas:

| Ejemplo     | Qué enseña                                                            |
|-------------|-----------------------------------------------------------------------|
| `hello`     | El programa más pequeño: escribe "Hello, world!"                      |
| `time`      | La fecha y la hora, y medir cuánto tarda algo                         |
| `memory`    | La memoria dinámica: listas y textos                                  |
| `storage`   | Guardar archivos, y contar cuántas veces se ha arrancado              |
| `records`   | Cambiar trozos de un archivo, por turnos con otros programas          |
| `database`  | Guardar registros en una base de datos, y buscarlos                   |
| `processes` | Arrancar otros programas y esperar su resultado                       |
| `client`    | Conectarse a un servidor de internet, `example.com`                   |
| `https`     | Pedir algo a un servidor con una conexión cifrada                     |
| `server`    | Recibir conexiones, en el puerto 8081                                 |
| `chat`      | Muchas conexiones a la vez: un chat, en el puerto 8082                |
| `web`       | Una página web con un botón, en el puerto 8080                        |
| `mqtt`      | La placa en Home Assistant, con un interruptor para el LED verde      |
| `blink`     | El LED verde de la placa: lo hace parpadear                           |
| `led`       | Salidas: hace parpadear un LED, en el GPIO 17                         |
| `pwm`       | PWM: regula la luz de un LED, en el GPIO 18                           |
| `button`    | Entradas: avisa cuando se pulsa un botón, en el GPIO 27               |
| `i2c`       | I2C: busca los aparatos conectados                                    |
| `spi`       | SPI: comprueba el bus, con un hilo entre los GPIO 10 y 9              |

En la tarjeta, los ejemplos están en la carpeta `examples`, donde no se arrancan. Las fuentes, como
`web.rs`, están en `examples/src`, y se pueden leer en "Files" de la
[página de administración](administration.md). Para usar un ejemplo, mueve desde ahí su archivo
`.elf` a `programs`. `make` también los deja en `build/examples`, y los puede poner con los programas, en la tarjeta o en una
placa:

    make sdcard EXAMPLES="web led"
    make update EXAMPLES=web

La manera más fácil de hacer uno nuevo es en una carpeta propia, con VSCode: véase
[Programas propios](projects.md). También se puede hacer dentro de este proyecto: copia `hello.rs`, u otro
ejemplo, de `examples/src/bin` a `programs/src/bin`, con un nombre propio:

    #![no_std]
    #![no_main]

    use programs::println;

    programs::program!(main);

    fn main() {
        println!("Hello, world!");
    }

`make sdcard` lo compila y lo deja en `build/sdcard/programs`. Para que el editor no marque
errores falsos, añádelo también a `programs/Cargo.toml`, como están los ejemplos en el suyo.

`main` también puede devolver un error. Entonces se escribe, y el programa acaba con el código 1:

    use programs::{Error, file};

    fn main() -> Result<(), Error> {
        file::write("estado.txt", "on")?;
        Ok(())
    }

La biblioteca, `programs`, ofrece:

    extern crate alloc; // para usar Vec, String, format!...
    use programs::{file, process};

    let datos = file::read("/config.txt")?;              // todo el archivo
    let mut archivo = file::File::open("/grande.bin")?;  // o a trozos
    let leidos = archivo.read(&mut buffer)?;
    for entrada in file::list("/programs")? { /* name, size, is_directory */ }

    let hijo = process::start("/programs/hello.elf", "argumentos")?;
    let resultado = hijo.wait()?;                        // Exit::Code(0) si ha ido bien
    let texto = process::arguments();                    // en el otro programa

Cada programa también puede guardar archivos, en su carpeta de la tarjeta:

    file::write("estado.txt", "encendido")?;             // el archivo entero, hasta 1 MiB
    file::append("medidas.txt", "21.5\n")?;              // al final, o lo crea
    let estado = file::read("estado.txt")?;
    file::remove("estado.txt")?;
    for entrada in file::list("")? { /* lo que ha guardado */ }

Las rutas que no empiezan por `/` están dentro de esa carpeta, que para `hello` es `/data/hello`.
El kernel la crea cuando hace falta. Los demás no pueden
leerla. Si se corta la corriente, cada archivo queda como era antes o después del cambio, nunca a
medias. Los nombres pueden tener letras sin acentos, cifras, `-`, `_` y `.`, pero no pueden
empezar ni acabar por un punto.

Cada programa puede tener 256 archivos y 64 MiB. Las fechas de los archivos son de 1980 hasta que
la placa sabe la hora. Escribir desgasta la tarjeta: en lugar de guardar cada medida, junta unas
cuantas y guárdalas una vez por minuto, por ejemplo.

Lo que no hace falta conservar, o es para otro programa, va en `/tmp`:

    file::write("/tmp/foto.jpg", foto)?;

Todos los programas pueden leer, cambiar y borrar lo que
hay, así que no es sitio para contraseñas. Se vacía cada vez que arranca la placa, también cuando se
reinicia sola. Entre todos los programas pueden tener allí 256 archivos y 64 MiB, sin carpetas. También
está en la tarjeta: escribir allí también la desgasta.

Lo que es para las personas va en `/shared`. Se queda allí, y puede tener carpetas dentro:

    file::create_directory("/shared/medidas")?;     // true, o false si ya estaba
    file::append("/shared/medidas/2027.csv", linea)?;
    file::rename("/shared/nuevo.csv", "/shared/viejo.csv")?;    // sustituye al que había
    let info = file::info("/shared/viejo.csv")?;    // info.size, info.date, info.is_directory
    file::remove_directory("/shared/vacia")?;
    let bytes = file::free_space()?;                // lo que todavía cabe

Todos los programas también pueden leer, cambiar y borrar lo que hay, con cualquier nombre que permita la
tarjeta. No tiene más límite que el espacio de la tarjeta, de la que se reservan 16 MiB para el resto. Se ve en
"Files", en la página de administración, y con [webdavd](https://github.com/jncss/zeroos-services) los
ordenadores de la red la abren como una carpeta más. `rename` también sirve para los archivos del programa y
para los de `/tmp`. Un programa no puede escribir en ningún otro sitio.

Para cambiar un trozo de un archivo grande sin volver a escribir el resto:

    use programs::file::Editable;

    let mut file = Editable::open("/shared/records.bin")?;      // o lo crea
    let count = file.read_at(4096, &mut record)?;   // desde una posición
    file.write_at(4096, record)?;                   // encima de lo que hay, o al final
    file.set_size(8192)?;                           // más corto, o más largo con ceros

Sirve donde el programa puede escribir, y los límites son los mismos. Cuando `write_at` vuelve, ya está en la tarjeta.
Si se va la luz antes, lo que se añade al final estará entero o no estará, pero lo que se escribe encima de otra cosa
puede quedar a medias, en bloques de 512 bytes: quien lo necesite todo o nada tiene que escribirlo primero en otro
sitio. Si alguien sustituye o borra el archivo, a partir de entonces el error es `NotFound`.

Varios programas pueden tener abierto el mismo archivo, y cada uno ve enseguida lo que hacen los demás. Para que no
se estorben, pueden hacer turnos:

    let file = file.lock_to_write(10_000)?;         // espera 10 s como mucho, o Error::Timeout

Hasta que este `file` se libera, o el programa termina por el motivo que sea, no lo tiene nadie más de los que lo
piden. Con `lock_to_read` pueden leer muchos a la vez, y no escribe nadie. No detiene a los que no lo piden.

Para datos que hay que buscar, un archivo puede ser una base de datos, con tablas hechas de structs: mira
[Bases de datos](databases.md).

Para saber la fecha y la hora:

    use programs::time::Time;

    let time = Time::wait(30_000)?;                 // hasta que se sepa, en ms
    println!("{}", time.local());                   // 2026-05-04 17:30:00
    let hour = time.local().hour;

La placa no tiene reloj propio: pide la hora a un servidor de internet cuando se conecta a la red.
Por eso tarda unos segundos en saberla, y sin internet no la sabe nunca. `Time::now()` no espera,
y da `None` hasta entonces. `local` usa la zona horaria de la configuración. Para medir cuánto
dura algo, usa `uptime_ms`, que nunca da saltos.

Y, para usar la red:

    use programs::net::{self, Connection};

    let direccion = net::wait(60_000)?;                  // hasta que haya red, en ms
    let mut conexion = Connection::open("example.com", 80)?; // o una dirección IP
    conexion.send(b"GET / HTTP/1.0\r\nHost: example.com\r\n\r\n")?;
    let respuesta = conexion.receive_to_end()?;          // hasta que el otro acabe
    let recibidos = conexion.receive(&mut buffer)?;      // o a trozos: 0 es el final

`receive` espera 30 segundos como máximo, o lo que diga `conexion.timeout_ms`. Si la placa
pierde la Wi-Fi, las conexiones se pierden: dan `Error::Lost`, y hay que abrir otras nuevas
después de `net::wait`. Nada de esto va cifrado: lo que se envía se puede ver por el camino.

Los programas de la misma placa también se pueden conectar entre ellos, con la dirección `localhost` o el
nombre de la placa: lo que se envían no sale por la Wi-Fi, pero la placa tiene que estar conectada a ella.

Para las direcciones `https`, que son las de casi todos los servicios de internet, y también para las `http`:

    use programs::http::Request;

    let respuesta = Request::get("https://example.com/data?day=1").send()?;
    println!("{}: {}", respuesta.status, respuesta.text());      // 200 si todo ha ido bien
    let respuesta = Request::post("https://example.com/new", b"{}")
        .header("Content-Type", "application/json")
        .send()?;

Las redirecciones no se siguen: con un estado como 301, la dirección nueva está en
`respuesta.header("Location")`. Para todo lo que vaya cifrado y no sea la web está `tls::Connection`, que
se usa como la de `net`; y `random::bytes` da números aleatorios que sirven para claves.

El servidor tiene que demostrar quién es, con un certificado para ese nombre firmado por una de las
autoridades en las que confían los navegadores. Si no lo hace, el error es `Error::Untrusted` y la petición
no se envía. También pasa con los aparatos de casa que se firman ellos mismos el certificado. Ten en cuenta que:

- Es TLS 1.3, que es de 2018. Los servidores que solo tienen versiones anteriores dan `Error::Refused`. Para
  algunos de los que tienen TLS 1.2, pon `request.is_older = true`: solo para ese servidor, y si no hay más remedio.
- Se comprueban las fechas de los certificados, y por eso la placa tiene que saber la hora: la espera medio
  minuto. Como la hora llega sin cifrar, alguien por el camino podría cambiarla, y hacer pasar por bueno un
  certificado caducado.
- No comprueba si un certificado se ha anulado antes de su fecha.
- Se ha escrito para este proyecto y se ha comparado con otras implementaciones, pero no lo ha revisado
  ningún experto. No le confíes nada que fuera grave perder.
- La lista de autoridades va dentro de cada programa, y ocupa 70 KiB. Para ponerla al día, haz
  `make authorities` y vuelve a compilar los programas.

Para los protocolos que cifran de alguna otra manera, `programs::crypto` tiene las piezas: SHA-2, HMAC, X25519,
Ed25519, P-256, ML-KEM, ChaCha20-Poly1305 y AES. Juntarlas bien es difícil: úsalas solo si no hay nada más que sirva.

Los programas también pueden ser servidores:

    use programs::net::Listener;

    let listener = Listener::open(8080)?;           // menos de 49152, y no el de la página
    let mut connection = listener.accept()?;        // espera a que alguien se conecte
    let (address, port) = connection.remote()?;

El puerto sigue abierto cuando la Wi-Fi se pierde y vuelve, y queda libre cuando el programa acaba.
Hasta 32 conexiones pueden esperar a que las acepten; las siguientes tienen que volver a probar.

Así, cada una espera a que acabe la anterior. Para atender muchas a la vez, hasta 50, está `Server`:

    use programs::server::{Event, Server};

    let mut server = Server::open(1234)?;
    loop {
        match server.next(1000)? {                  // espera a que pase algo, 1 s como máximo
            Some(Event::Connected(client)) => server.send(client, "Hola\n"),
            Some(Event::Received(client, data)) => server.send(client, data),
            Some(Event::Left(_)) | None => {}
        }
    }

Aquí nadie detiene a los demás: `send` no espera, y lo que un cliente aún no ha cogido se envía en
las llamadas siguientes a `next`. Lo que envía un cliente puede llegar en varias partes, o varios
mensajes juntos, y el programa tiene que buscar dónde acaba cada uno: el ejemplo `chat` lo hace con
líneas. Un cliente que no lee se desconecta cuando ya tiene 256 KiB esperándolo; `waiting` dice
cuántos hay, para quien quiera enviar menos. `disconnect`, `clients` y `address` desconectan un
cliente, los listan y dicen de dónde viene cada uno.

Para cualquier otra cosa, como atender clientes y una conexión con otro servidor en el mismo
programa, `net::wait_any` espera varias conexiones y puertos, y dice qué se puede hacer con cada
uno; `send_some` envía solo lo que cabe sin esperar; y `Connection::start` empieza una conexión sin
esperar a que el otro extremo responda: `wait_any` dice cuándo se le puede enviar algo.

Un servidor también puede tener un nombre propio, para que la gente no tenga que recordar su puerto
ni el de los demás: con `net::Name`, la placa también responde a ese nombre en la red local mientras
el programa lo conserva.

    use programs::net::Name;

    let name = Name::open("lamp")?;                 // http://lamp.local

Si ya lo tiene otro aparato, el registro lo dice, y se vuelve a probar cada minuto.

Para páginas web, la biblioteca ya lo hace:

    use programs::web::{Answer, Server};

    let mut server = Server::open(8080)?;
    loop {
        server.attend(1000, |request| match (request.method, request.path) {
            ("GET", "/") => Answer::page("<h1>Hola</h1>".into()),
            _ => Answer::not_found(),
        })?;
    }

Ten en cuenta que cualquiera de la red puede conectarse a un servidor.

Un servidor también puede cifrar, para que los navegadores lo abran con `https`. `tls::server` no toca la red: toma lo
que llega, y deja en `outgoing` lo que hay que enviar. Por eso sirve tanto con `Connection` como con `Server`:

    use programs::{crypto::p256::PrivateKey, random};
    use programs::tls::{issuer::Authority, server::Session};

    let key = PrivateKey::from_bytes(&random::bytes()?).ok_or(Error::Invalid)?;
    let authority = Authority::new(key, "Mi casa", &["local"], now); // segundos desde 1970
    let identity = authority.issue(other_key, &["home.local"], now).ok_or(Error::Invalid)?;

    let mut session = Session::new(vec![Rc::new(identity)], [random::bytes()?, random::bytes()?]);
    let text = session.receive(&arrived)?;          // lo que dice el visitante, si hay algo
    session.send(b"hello");                         // cuando session.is_ready()
    connection.send(&session.outgoing)?;            // también después de receive, o si falla
    session.outgoing.clear();

A los navegadores hay que darles `authority.certificate()` una sola vez, y hay que guardar la autoridad: su `key()` en
`/data`, donde ningún otro programa puede leerla. Solo puede dar certificados para nombres con las terminaciones con las
que se creó. Para los de una autoridad que todos conocen, como Let's Encrypt, están `issuer::request` e
`Identity::from_pem`. Para cifrar una página web que ya existe, [proxyd](https://github.com/jncss/zeroos-services) lo
hace todo sin escribir nada.

Para enviar medidas a Home Assistant y sistemas parecidos, y recibir órdenes de ellos, está MQTT. Hace
falta un servidor en la red, como Mosquitto:

    use programs::mqtt::{Client, Options};

    let mut client = Client::open(&Options {
        user: "me",
        password: "...",
        ..Options::new("192.168.1.10", "kitchen")   // el servidor, y un nombre para el programa
    })?;
    client.publish("kitchen/temperature", "21.5")?; // para quien esté suscrito ahora
    client.retain("kitchen/light", "ON")?;          // el servidor lo guarda para los que vengan después
    client.subscribe("kitchen/light/set")?;
    while let Some(message) = client.receive(1000)? { /* message.topic, message.text() */ }

Pon la dirección del servidor: los nombres acabados en `.local` no se buscan, salvo el de la
propia placa. Cada programa necesita un
nombre distinto, o el servidor cierra la conexión del otro. Aquí `receive` espera 1000 ms, y también hace
saber al servidor que el programa sigue ahí: úsalo en lugar de `sleep_ms`, para que no pase más de un
minuto sin llamarlo. Con `farewell`, el servidor publica un mensaje si el programa falla o se
desenchufa la placa. Los mensajes se envían sin confirmación (QoS 0): los que están de camino cuando se
pierde la conexión pueden no llegar. Después de un error hay que abrir una conexión nueva: lo más fácil es dejar
que el programa acabe con el error, y el kernel lo vuelve a arrancar. **Nada va cifrado, ni la
contraseña**: solo es para una red de confianza.

El ejemplo `mqtt` lo enseña todo. La primera vez crea `/data/mqtt/mqtt.txt`: escribe ahí la dirección del
servidor, el usuario y la contraseña, en "Files" de la página, y vuelve a arrancarlo. Home Assistant, con la
integración MQTT, muestra entonces la placa por sí solo. Cada placa necesita un `name` distinto.

Los programas también pueden usar los pines del conector de 40:

    use programs::pin::{Input, Output, Pull};

    let mut led = Output::open(17, false)?;         // GPIO 17, apagado
    led.set(true);
    let button = Input::open(27, Pull::Up)?;        // el botón va entre el pin y GND
    if !button.is_high() { /* está pulsado */ }

El LED verde de la placa es una salida más, y no hay que conectar nada:

    use programs::pin::BOARD_LED;

    let mut led = Output::open(BOARD_LED, true)?;   // encendido, como cuando no lo usa ningún programa

Los pines son los GPIO del 2 al 13 y del 16 al 27; los demás son de la placa, del puerto serie o
de lo que identifica las placas que se enchufan encima. El 2 y el 3 tienen una resistencia fija
hacia arriba. Cada pin solo es de un programa a la vez.
Cuando el programa acaba, aunque sea por un error, o si el kernel se detiene, el pin vuelve a ser
una entrada. La biblioteca mira el nivel cuando se le pide, y `sleep_ms` tarda como mínimo 10 ms:
no sirve para señales rápidas.

**Los pines van a 3,3 V: 5 V estropean la placa.** Cada salida da como mucho 16 mA: un LED
necesita una resistencia, por ejemplo de 330 ohmios, y un motor o un relé no se pueden conectar
directamente.

Para regular la luz de un LED o mover un servo, el chip puede hacer subir y bajar un pin por sí solo
(PWM), mucho más deprisa y con más precisión que un programa:

    use programs::pin::Pwm;

    let mut led = Pwm::open(18, 1000)?;             // GPIO 18, 1000 veces por segundo
    led.set_percent(25)?;
    let mut servo = Pwm::open(13, 50)?;             // un servo: 50 veces por segundo
    servo.set_pulse_us(1500)?;                      // 1,5 ms cada vez: en medio

Solo pueden hacerlo los GPIO 12, 13, 18 y 19, y dos como máximo: el 12 y el 18 comparten un canal, y el
13 y el 19 también. Empieza a nivel bajo, y va de 1 a 100.000 veces por segundo. Un servo necesita una
alimentación propia de 5 V, con el GND unido al de la placa: al pin solo va la señal.

Los sensores, las pantallas pequeñas y otros aparatos se pueden conectar por I2C, con dos hilos
que comparten todos:

    use programs::i2c::Device;

    let mut sensor = Device::open(0x48)?;           // la dirección del aparato
    let mut value = [0; 2];
    sensor.write_read(&[0], &mut value)?;           // pide el registro 0, y lo lee
    sensor.write(&[1, 0x60])?;                      // escribe en el registro 1

SDA va al GPIO 2 y SCL al GPIO 3, y no hacen falta resistencias, porque la placa ya las tiene. El
aparato también debe funcionar a 3,3 V. Su dirección, de 0x08 a 0x77, está en su documentación, y
el ejemplo `i2c` muestra cuáles responden. Si no hay nada, la transferencia da `Error::NotFound`.
Cada dirección solo es de un programa a la vez, y mientras hay una abierta esos dos pines no se
pueden usar para nada más. Se pueden enviar o leer hasta 4096 bytes de una vez, a 100 kHz, o a
400 kHz con `Device::open_fast`. Los aparatos que retienen el reloj para pedir tiempo quizá no
funcionen bien, por un defecto del chip de la placa.

Muchas pantallas y los sensores más rápidos usan SPI:

    use programs::spi::Device;

    let mut sensor = Device::open(0, 1_000_000, 0)?; // aparato 0, a 1 MHz, modo 0
    let mut value = [0; 2];
    sensor.write_read(&[0x80], &mut value)?;        // envía 0x80, y lee la respuesta
    sensor.write(&[1, 0x60])?;                      // solo envía
    sensor.transfer(&mut data)?;                    // envía y recibe a la vez

MOSI va al GPIO 10, MISO al GPIO 9 y SCLK al GPIO 11. El hilo que elige el aparato (CS o CE) va al GPIO 8
para el aparato 0, o al GPIO 7 para el aparato 1. Deben funcionar a 3,3 V. La velocidad, de 100 kHz a
50 MHz, y el modo, de 0 a 3, están en la documentación del aparato. Cada uno solo es de un programa a la
vez, y mientras hay uno abierto esos pines no se pueden usar para nada más. En cada transferencia caben
hasta 4096 bytes: la imagen de una pantalla hay que enviarla a trozos. Con SPI nada dice si el aparato
está: si no está, lo que se lee no significa nada.

Todo esto se hace con llamadas al kernel, descritas en `programs/src/abi.rs`. Los límites
son:

- 255 programas en marcha, y 64 archivos, carpetas, programas, conexiones, puertos, nombres,
  pines o aparatos I2C o SPI abiertos por cada uno. Entre todos, 128 conexiones.
- 64 KiB de pila por programa.
- Toda la memoria libre menos 32 MiB, que quedan reservados para el kernel. Cada zona mide como
  mucho 128 MiB, y ocupa una potencia de dos.
- `f32` y `f64` funcionan, pero calculados por software: no se pueden usar los registros de
  coma flotante.
