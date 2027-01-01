# ZeroOS

[English](README.md) · [Català](README.ca.md) · **Español**

Un sistema operativo pequeño para la Raspberry Pi Zero 2 W, escrito desde cero en Rust, sin Linux ni
ninguna biblioteca externa. La placa arranca en pocos segundos, se conecta al Wi-Fi, ejecuta los
programas de su microSD y se administra desde el navegador o desde el ordenador, sin pantalla ni
teclado.

El código, los mensajes y la página de administración están en inglés.

## Qué hace

- **Programas.** Ejecuta a la vez los de la tarjeta, en los cuatro núcleos y cada uno en su memoria: si
  uno falla no afecta a los demás, y se vuelve a arrancar. Se hacen en Rust, con una biblioteca para
  archivos, red, páginas web, pines, I2C y fecha y hora, y hay un ejemplo breve de cada cosa.
- **Página de administración.** El estado de la placa, los programas, los archivos, el Wi-Fi, la
  configuración, las actualizaciones y los registros, desde cualquier navegador, con usuario y
  contraseña.
- **Tareas programadas.** Pone en marcha y detiene programas, o se reinicia, a las horas que elijas, como
  el cron de Linux pero sin tener que saber cómo se escribe.
- **Actualizaciones por red.** El kernel, los programas y la configuración se cambian sin sacar la
  tarjeta. Un kernel nuevo o una configuración nueva primero se prueban: si la placa no vuelve a la
  red, recupera sola los anteriores.
- **Red.** Wi-Fi de 2,4 GHz con WPA2, dirección automática o fija, un nombre como `zeroos.local`, y hora
  de internet. Los programas se pueden conectar a servidores y hacer de servidor.
- **Se cuida sola.** Guarda un registro en la tarjeta, se reinicia después de un error fatal o si se
  cuelga, y está hecha para que un corte de corriente no deje archivos a medias.
- **Pantalla.** Los mensajes salen por HDMI, en colores, y por el puerto serie, pero no hacen falta ni una ni otro.

Lo que no tiene: USB, Bluetooth, sonido, gráficos para los programas ni conexiones cifradas (HTTPS).
Solo funciona en la Zero 2 W, y es para una red de confianza.

## Para empezar

Hacen falta una Raspberry Pi Zero 2 W, una microSD, una red Wi-Fi de 2,4 GHz con WPA2 y un ordenador con
Linux que tenga `make`, `curl` y `rustup`, que instala solo todo lo demás.

1. Crea la clave de las actualizaciones y compílalo todo. Esto también descarga el firmware de la placa
   y el del chip Wi-Fi:

       make key
       make sdcard

2. Crea la configuración, `build/sdcard/settings.txt`, a partir del ejemplo:

       cp sd/settings-example.txt build/sdcard/settings.txt

   Rellena como mínimo esto, y quita el `#` de las tres últimas líneas. La de `update.key` es la que
   muestra `make key`:

       wifi.country=ES
       wifi.ssid=nombre-de-la-red
       wifi.password=tu-contraseña
       update.key=...
       admin.user=admin
       admin.password=...

3. Formatea la primera partición de la tarjeta (tabla MBR) en FAT32 y copia en su raíz el **contenido**
   de `build/sdcard/`.
4. Pon la tarjeta en la placa y enchúfala. El LED verde queda encendido, y en unos 10 segundos la placa
   está en la red.
5. Abre `http://zeroos.local:88/` en el navegador y entra. Si el ordenador no encuentra el nombre, usa la
   dirección de la placa: sale en la pantalla, si la hay, y en la lista de dispositivos del router, con
   el nombre `zeroos`. Véase [Nombre y dirección](#nombre-y-dirección).

A partir de aquí, la tarjeta se puede quedar en la placa: los programas, la configuración y las
versiones nuevas van por la [página de administración](#página-de-administración) o
[desde el ordenador](#desde-el-ordenador).

La tarjeta queda ordenada así:

    bootcode.bin, start.elf, fixup.dat, config.txt   la placa los quiere aquí
    tryboot.txt                                      para probar otro kernel
    settings.txt                                     tu configuración
    crontab.txt                                      lo que se hace a ciertas horas, si hay algo
    programs/                                        tus programas
    examples/                                        programas que no se arrancan, y sus fuentes
    data/                                            lo que guardan los programas
    system/                                          el kernel, sus archivos y los registros

### Consola serie (opcional)

Los mensajes también salen por la UART a 115200 baudios, con el formato del [registro](#registro). Hace falta un
adaptador USB-serie **de 3,3 V** (5 V pueden dañar la placa):

| Adaptador | Raspberry Pi     |
|-----------|------------------|
| GND       | pin 6 (GND)      |
| RX        | pin 8 (GPIO 14)  |
| TX        | pin 10 (GPIO 15) |

Para abrirla, por ejemplo: `picocom -b 115200 /dev/ttyUSB0`.

Si la placa no llega a la red y no hay pantalla, aquí se ve por qué. Con `serial.colors=yes` en la
configuración, los mensajes tienen colores, que no todos los terminales saben mostrar.

## Programas

Al arrancar, el kernel pone en marcha los programas de la carpeta `programs` de la microSD:
los archivos acabados en `.elf`. Para elegirlos, pon sus nombres en `settings.txt`:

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

En `programs` solo hay uno: `hello`, el más pequeño, que escribe "Hello, world!". En `examples` hay
uno breve para cada cosa que pueden hacer los programas:

| Ejemplo     | Qué enseña                                                            |
|-------------|-----------------------------------------------------------------------|
| `time`      | La fecha y la hora, y medir cuánto tarda algo                         |
| `memory`    | La memoria dinámica: listas y textos                                  |
| `storage`   | Guardar archivos, y contar cuántas veces se ha arrancado              |
| `processes` | Arrancar otros programas y esperar su resultado                       |
| `client`    | Conectarse a un servidor de internet, `example.com`                   |
| `server`    | Recibir conexiones, en el puerto 8081                                 |
| `web`       | Una página web con un botón, en el puerto 8080                        |
| `blink`     | El LED verde de la placa: lo hace parpadear                           |
| `led`       | Salidas: hace parpadear un LED, en el GPIO 17                         |
| `button`    | Entradas: avisa cuando se pulsa un botón, en el GPIO 27               |
| `i2c`       | I2C: busca los aparatos conectados                                    |

En la tarjeta, los ejemplos están en la carpeta `examples`, donde no se arrancan. Al lado de cada uno
está el código fuente, como `web.rs`, que se puede leer en "Files" de la
[página de administración](#página-de-administración). Para usar un ejemplo, mueve desde ahí su archivo
`.elf` a `programs`. `make` también los deja en `build/examples`, y los puede poner con los programas, en la tarjeta o en una
placa:

    make sdcard EXAMPLES="web led"
    make update EXAMPLES=web

Para hacer uno nuevo, copia `hello.rs`, o un ejemplo, a `programs/src/bin` con un nombre propio:

    #![no_std]
    #![no_main]

    use programs::println;

    programs::program!(main);

    fn main() {
        println!("Hello, world!");
    }

`make sdcard` lo compila y lo deja en `build/sdcard/programs`. Para que el editor no marque
errores falsos, añádelo también a `programs/Cargo.toml`, como `hello`.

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
El kernel la crea cuando hace falta. Un programa solo puede escribir allí, y los demás no pueden
leerla. Si se corta la corriente, cada archivo queda como era antes o después del cambio, nunca a
medias. Los nombres pueden tener letras sin acentos, cifras, `-`, `_` y `.`, pero no pueden
empezar ni acabar por un punto.

Cada programa puede tener 256 archivos y 64 MiB. Las fechas de los archivos son de 1980 hasta que
la placa sabe la hora. Escribir desgasta la tarjeta: en lugar de guardar cada medida, junta unas
cuantas y guárdalas una vez por minuto, por ejemplo.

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
después de `net::wait`. Nada va cifrado: no se pueden leer páginas `https`, y lo que se envía se
puede ver por el camino.

Los programas también pueden ser servidores:

    use programs::net::Listener;

    let listener = Listener::open(8080)?;           // menos de 49152, y no el de la página
    let mut connection = listener.accept()?;        // espera a que alguien se conecte
    let (address, port) = connection.remote()?;

El puerto sigue abierto cuando la Wi-Fi se pierde y vuelve, y queda libre cuando el programa
acaba. Hasta 8 conexiones pueden esperar a que las acepten; las siguientes tienen que volver a
probar. Para atender varias a la vez, `accept_within(10)` espera 10 ms como máximo, y `receive`
no espera si `timeout_ms` es 0. Para páginas web, la biblioteca ya lo hace:

    use programs::web::{Answer, Server};

    let mut server = Server::open(8080)?;
    loop {
        server.attend(1000, |request| match (request.method, request.path) {
            ("GET", "/") => Answer::page("<h1>Hola</h1>".into()),
            _ => Answer::not_found(),
        })?;
    }

Ten en cuenta que cualquiera de la red puede conectarse a un servidor.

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

Todo esto se hace con llamadas al kernel, descritas en `programs/src/abi.rs`. Los límites
son:

- 255 programas en marcha, y 16 archivos, carpetas, programas, conexiones, puertos,
  pines o aparatos I2C abiertos por cada uno. Entre todos, 32 conexiones.
- 64 KiB de pila por programa.
- Toda la memoria libre menos 32 MiB, que quedan reservados para el kernel. Cada zona mide como
  mucho 128 MiB, y ocupa una potencia de dos.
- `f32` y `f64` funcionan, pero calculados por software: no se pueden usar los registros de
  coma flotante.

## Página de administración

La placa tiene una página web para administrarla desde cualquier navegador. Para activarla, añade un
usuario y una contraseña, de 8 a 64 caracteres, a `settings.txt`:

    admin.user=admin
    admin.password=...

Después abre `http://zeroos.local:88/`, o lo mismo con la dirección de la placa. Para
otro puerto, del 1 al 49151, está `admin.port`. Sin usuario y contraseña no hay página.

| Apartado | Para qué sirve                                                                            |
| -------- | ----------------------------------------------------------------------------------------- |
| Overview | Estado de la placa: carga, memoria, temperatura, tarjeta, red                             |
| Programs | Ponerlos en marcha, pararlos, añadir, quitar y elegir cuáles arrancan solos               |
| Schedule | Lo que la placa hace sola a ciertas horas: mira [Tareas programadas](#tareas-programadas) |
| Files    | Subir, bajar, editar, cambiar de nombre, copiar, mover y borrar archivos                  |
| Wi-Fi    | La conexión actual y las redes cercanas                                                   |
| Settings | `settings.txt`, como formulario o como texto                                              |
| Update   | Instalar un kernel y programas                                                            |
| Backup   | Una copia de lo que es tuyo en la tarjeta, en un solo archivo, y recuperarla              |
| Console  | Lo que dice la placa, a medida que sale; «Screen» muestra una copia exacta de su pantalla, también sin monitor |
| Logs     | Los mensajes de cada arranque: todos, solo los problemas o los de un solo origen          |

También puede reiniciar la placa y apagarla; para volver a encenderla, desenchúfala y enchúfala.

Un kernel nuevo y una configuración nueva quedan a prueba, como con `make update`: la placa se
reinicia, y la página los confirma sola si puede volver a entrar. Si no, la placa vuelve a los
anteriores al cabo de 3 minutos. Si cambia la dirección o el puerto, la página da el enlace nuevo,
donde tienes que entrar y pulsar "Keep". Los programas que arrancan solos se guardan sin reiniciar.

Lo que la placa necesita para arrancar se puede leer pero no cambiar en "Files": la carpeta `system`,
los archivos del firmware, `settings.txt`, que se cambia en "Settings", y `crontab.txt`, en "Schedule".

Para mover algo a otra carpeta, pulsa "Move" a su lado, o marca varias cosas en una pantalla ancha y
pulsa "Move" arriba. Así, un programa de `examples`, o de cualquier otra carpeta, se pasa a
`programs` cuando hace falta.

"Copy" funciona igual, solo con archivos, y deja el original donde estaba. Si es uno solo, se le puede poner
otro nombre: en la misma carpeta, propone `hello-copy.elf`. La placa hace la copia sola, sin pasar por la
red. Los archivos que la placa necesita para arrancar también se pueden copiar.

Los archivos de texto de hasta 1 MiB se abren en un editor pulsando su nombre. El código sale en colores:
Rust, C, JavaScript, Python, shell, HTML, CSS, JSON, TOML y YAML, hasta 100 KiB.

Si un programa se borra o se mueve fuera de `programs`, también se quita de la configuración, para que la
placa no intente arrancarlo; si cambia de nombre, también cambia allí. Las tareas de "Schedule" se quedan,
marcadas con "not on the card".

Si se va la corriente justo mientras se cambia un nombre o se mueve algo, puede quedar con los dos
nombres. No se pierde nada, pero revisa la tarjeta en un ordenador (`fsck.fat` o `chkdsk`) antes de
borrar ninguno.

Los archivos de más de 1 MiB se envían y se copian a trozos, con un nombre acabado en `.part` hasta que están
completos. Cuando se envían, el registro dice cuánto ha tardado, y en qué se ha gastado el tiempo: recibir
los trozos, comprobarlos, escribirlos en la tarjeta o esperar el siguiente. "Cancel" detiene la
transferencia y borra lo que había llegado o se había copiado; si ya había un archivo con ese nombre, se queda como
estaba. Los más pequeños se envían de una vez: el que se está enviando llega, y los siguientes ya no
se envían.

"Backup" descarga en un solo archivo ZIP, que cualquier ordenador puede abrir, lo que elijas: la
configuración, las tareas programadas, los programas, lo que han guardado y, si quieres, los demás
archivos de la tarjeta. Para recuperarlo, suelta el archivo en la misma sección: puedes volver a elegir, y
el archivo se comprueba entero antes de cambiar nada. Lo que la tarjeta tiene con los mismos nombres se
sustituye, y el resto se queda. La configuración va al final, a prueba si hace falta. El archivo lleva
dentro las contraseñas y la clave, sin cifrar: guárdalo en un lugar seguro.

Para pasar a otra tarjeta, hazla con `make sdcard`, con la Wi-Fi y el usuario y la contraseña de la
página en su `settings.txt`. Cuando se abra la página, recupera la copia. El kernel y el firmware no están.

Los tamaños cuentan de 1024 en 1024, en KiB y MiB. Un gestor de archivos que cuente de 1000 en 1000
muestra un número mayor para el mismo archivo: 71,0 MB son 67,7 MiB.

La página forma parte del kernel, y no usa HTTPS. En su lugar, la contraseña no viaja nunca por la
red: el navegador solo demuestra que la sabe, y ambos extremos sacan de ella una clave para cifrar y
firmar todo lo que se piden y se responden. Tras 5 contraseñas erróneas desde la misma dirección, tiene
que esperar 30 segundos, y una sesión termina tras 10 minutos sin usarse. Aun así:

- Quien grabe una entrada puede probar contraseñas en su ordenador. Elige una larga.
- Sin HTTPS, el navegador no puede saber si alguien de la red ha cambiado la página antes de llegar.
  Úsala solo en una red de confianza, y no abras el puerto a internet.
- Quien tenga la tarjeta puede leer la contraseña, como la de la Wi-Fi.

## Tareas programadas

La placa puede poner en marcha y detener programas, o reiniciarse, a ciertas horas. En "Schedule", en la
[página de administración](#página-de-administración), pulsa "Add job" y elige cuándo y qué: cada tantos
minutos u horas, cada día, algunos días de la semana o una vez al mes. Antes de guardarlo se ven las
próximas veces. Cada tarea se puede apagar sin quitarla, o hacer al instante para probarla, y la tabla
dice cómo fue la última vez.

Las tareas están en `crontab.txt`, en la raíz de la tarjeta, con el formato del cron de Linux. En "Text" se
puede editar todo el archivo:

    # minute hour day month weekday  what
    0 8 * * 1-5       start lights on
    0 23 * * *        stop lights
    */15 9-17 * * *   start storage
    # 0 4 * * 0       reboot

Los campos son minuto, hora, día, mes y día de la semana. Cada uno puede ser `*`, un número, un intervalo
como `1-5`, una lista como `1,15`, o pasos como `*/15` y `8-20/2`. Los meses y los días de la semana también
pueden ser `jan` o `mon`, en inglés, y el domingo es 0 o 7. Si se eligen a la vez el día del mes y el de la
semana, basta con uno de los dos. También sirven `@hourly`, `@daily`, `@weekly`, `@monthly` y `@yearly`. Una
línea con `#` delante es un comentario o, si sin el `#` sería una tarea, una tarea apagada.

Lo que se puede hacer es:

| Orden                             | Qué hace                                              |
| --------------------------------- | ----------------------------------------------------- |
| `start <programa> [argumentos]`   | Lo pone en marcha, si no lo está ya                   |
| `stop <programa>`                 | Lo detiene, si está en marcha                         |
| `restart <programa> [argumentos]` | Lo pone en marcha, y antes lo detiene si ya lo estaba |
| `reboot`                          | Reinicia la placa, si lleva 5 minutos encendida       |

Es lo mismo que hacerlo en "Programs": un programa que falla se vuelve a arrancar, sin esperar a la vez
siguiente. Los argumentos son un texto que el programa recibe con `process::arguments()`.

Las horas son las de la [zona horaria](#red) de la placa. Cuando se adelanta el reloj, una tarea de
una hora que ese día no existe se hace justo después del cambio; cuando se atrasa, no se hace dos veces. La
placa tiene que saber la hora: hasta que la red no se la dice no hace nada, y lo que se tenía que hacer
mientras estaba apagada no se hace más tarde. Cada tarea hecha deja una línea en el [registro](#registro).
Puede haber hasta 100 tareas.

## Desde el ordenador

Lo mismo se puede hacer con `make`, desde la carpeta del proyecto. La clave de `make key`
demuestra que eres tú. Las órdenes van a `zeroos.local`: si la placa tiene otro nombre, o el ordenador
no la encuentra por el nombre, añade `BOARD` con el nombre o la dirección:

    make logs BOARD=192.168.1.50

Para no escribirlo cada vez, `export BOARD=192.168.1.50` la deja elegida en ese terminal. Las órdenes
van por el mismo puerto que la página, aunque no la haya. Si `admin.port` no es 88, hay que decirlo:
`BOARD=zeroos.local:8080`.

### Actualizar

Cuando la placa está conectada al Wi-Fi, el kernel y los programas se pueden actualizar sin
sacar la microSD. Si todavía no hay clave, créala, una sola vez:

    make key

Muestra una línea como `update.key=...`, que hay que añadir al `settings.txt` de la tarjeta.
El ordenador guarda la clave en el archivo `update.key`, que no forma parte del proyecto. A
partir de ahí:

    make update

Compila el kernel y los programas y los envía. Si el kernel ha cambiado, la placa lo
comprueba, lo escribe en la tarjeta, se reinicia para probarlo y, si el ordenador puede
volver a conectarse a ella, se lo queda. Después escribe los programas que hayan cambiado y,
sin reiniciar la placa, vuelve a arrancar los que funcionaban y los que se arrancan con ella. Al
final escribe los ejemplos y las fuentes que hayan cambiado en la carpeta `examples`; si has movido alguno
a `programs`, allí no se cambia, a no ser que lo elijas con `EXAMPLES`. En total tarda menos de un
minuto.

La tarjeta tiene dos kernels, `system/kernel-a.img` y `system/kernel-b.img`, de 1 MiB cada
uno. El nuevo se escribe siempre en el lugar del que no se usa, de modo que la placa puede
arrancar aunque se corte la corriente. Si el kernel nuevo se cuelga, el watchdog del chip
reinicia la placa antes de 15 segundos con el anterior; si no se confirma, la placa vuelve a
él sola al cabo de 3 minutos. Si se cuelga antes de activar el watchdog, desenchufa la placa
y vuelve a enchufarla.

Solo puede actualizar la placa quien tenga la clave: cada actualización va firmada y no se
puede repetir. No va cifrada, pero ni el kernel ni los programas tienen nada secreto. Como
la contraseña, la clave la puede leer quien tenga la tarjeta. Sin `update.key` en
`settings.txt`, la placa no acepta actualizaciones.

Los programas que ya no están en el proyecto no se borran de la tarjeta: mira
[Programas de la placa](#programas-de-la-placa). El firmware hay que seguir copiándolo a mano.

### Programas de la placa

Para ver cómo están los programas de la placa:

    make programs

    * hello  ended with code 0, 2 min ago
    * web    running for 2 min
      led    not started
    (*: it starts with the board)

El asterisco marca los que se arrancan con la placa. Para arrancar uno, detenerlo o ambas
cosas, añade el nombre:

    make programs START=led
    make programs STOP=web
    make programs RESTART=web

Un programa se detiene haga lo que haga, junto con los que haya arrancado, y su memoria,
conexiones, puertos y pines vuelven a quedar libres. Sigue detenido hasta que se vuelve a
arrancar o se reinicia la placa: lo que se arranca con la placa se elige en
`programs.startup`. Lo que escriben los programas está en el [registro](#registro), y también se
puede ver a medida que sale:

    make watch

Empieza por los últimos mensajes y sigue hasta que se pulsa Ctrl+C, aunque la placa se reinicie.
Son los de la pantalla: también están los del kernel.

Para borrar programas de la tarjeta, cuando están detenidos:

    make programs REMOVE="led web"

También se quitan de `programs.startup` y de los demás parámetros. Lo que han guardado se queda: mira
[Archivos de los programas](#archivos-de-los-programas).

Para reiniciar toda la placa, usa `make restart`.

### Archivos de los programas

Para ver qué han guardado los programas, bajarlo al ordenador, enviarlo o borrarlo:

    make files
    make files GET=storage
    make files GET=storage/starts.txt
    make files SEND=storage/starts.txt
    make files REMOVE=storage/starts.txt

Se bajan a `build/files/storage/`, encima de los que ya haya, y se envían desde allí: se puede
bajar un archivo, cambiarlo y volver a enviarlo. Para enviarlos, pueden ocupar hasta 1 MiB. Un
programa en marcha no se da cuenta hasta que vuelve a leer el archivo, y puede escribir encima: es
mejor detenerlo antes.

Solo puede hacerlo quien tiene la clave, pero los archivos y los mensajes no van cifrados: se
pueden ver por el camino.

### Cambiar la configuración

La configuración también se puede cambiar por la red. Edita `build/sdcard/settings.txt`, en
el ordenador, y envíalo:

    make settings

El archivo entero sustituye al de la tarjeta. Por tanto, debe contener toda la configuración,
incluida la misma `update.key`: la clave solo se puede cambiar en la tarjeta. Si el archivo
tiene algún error, la placa lo rechaza. Si no, se reinicia para probarlo y, si el ordenador
puede volver a conectarse a ella, se lo queda. Si no puede conectarse, por ejemplo porque la
contraseña no es correcta, la placa vuelve sola a la configuración anterior al cabo de 3
minutos, o cuando se desenchufa y se vuelve a enchufar.

Si cambia `net.address`, el ordenador también busca la placa en la dirección nueva. Si la
placa deja de tener una dirección fija, la busca por el nombre; si no la encuentra, el cambio
se deshace.

El archivo se envía cifrado con la clave, porque contiene la contraseña de la red. La orden
muestra qué parámetros cambian, pero no sus valores.

## Registro

Los mensajes del kernel y los de los programas son todos iguales: cuándo, cómo es de grave, quién lo escribe y qué
dice.

    2026-12-31
    23:43:30.118        hello    waiting for the network
    23:43:33.268        wifi     connected (channel 7, -29 dBm)
    23:43:36.395        hello  | Hello, world!
    23:43:36.395        hello    ended with code 0
    23:43:37.030        start    ready in 7.0 s: http://zeroos.local:88/
    23:43:40.191 ERROR  blink    not found

Lo que escribe un programa lleva una `|`. Hay cuatro niveles:

| Nivel    | Qué es                                                                  | En la pantalla |
|----------|-------------------------------------------------------------------------|----------------|
| `detail` | Solo sirve para buscar un problema, como la versión del firmware        | No sale        |
| (nada)   | Lo que pasa normalmente                                                 | Gris           |
| `WARN`   | Algo no va como debería, pero la placa sigue                            | Amarillo       |
| `ERROR`  | Algo no se ha podido hacer. `FATAL`, si detiene el kernel               | Rojo           |

La pantalla muestra los segundos desde el arranque en lugar de la hora. Cuando la placa ya se puede usar, dice
`ready`, con la dirección de la página y cuántos errores y avisos ha habido: en verde si no hay ninguno y en amarillo
si los hay. Después de 30 segundos sin red, lo dice.

Los mensajes también se guardan en la microSD, en `system/logs`, y así no se pierde lo que ha pasado antes de
desenchufar la placa. La placa no sabe la hora hasta que le llega de internet, unos segundos después de arrancar:
entonces también la añade a los mensajes anteriores. Sin internet, solo están los segundos desde el arranque. En
la [página de administración](#página-de-administración), «Console» los muestra a medida que salen y «Logs», los de
cada arranque. También se pueden descargar al ordenador con la misma clave que las actualizaciones:

    make logs

Los deja en `build/logs/`, un archivo por cada arranque de la placa. El último es el del
arranque actual. Si la placa no se conecta a la red, los archivos también se pueden leer
poniendo la tarjeta en el ordenador.

Hay 16 archivos de hasta 64 KiB: cuando ya se han usado todos, se escribe sobre el más
antiguo. Las novedades se guardan una vez por segundo, de modo que al desenchufar la placa
se pierde como mucho el último segundo.

Si un error detiene el kernel (`***`), el mensaje también se guarda, en
`system/logs/error.bin`. El arranque siguiente lo añade al final del registro del que ha
fallado, y lo dice en el suyo. El archivo se reserva cuando arranca la placa, y se escribe
sin usar el sistema de archivos, que podría ser lo que ha fallado. Los errores de antes de
que empiece el registro, más o menos un segundo después de arrancar, solo se ven en la
pantalla.

Una vez guardado el error, la placa se reinicia sola a los 10 segundos, que dan tiempo a leer
la pantalla. Tras 3 errores seguidos se queda detenida, hasta que se desenchufa y se vuelve a
enchufar. Un error después de haber funcionado 10 minutos o más no cuenta como seguido. Si el
error es de antes de que empiece el registro, la placa tampoco se reinicia, porque no podría
contarlos.

Si el kernel se cuelga, también es un error. Un núcleo que no atiende su temporizador durante
5 segundos detiene el kernel, y el mensaje dice dónde estaba (`ELR`). Si ningún núcleo puede
hacer ni eso, el watchdog del chip reinicia la placa a los 15 segundos: entonces el registro
solo dice que el kernel no ha podido guardar por qué. Un programa que no acaba nunca no cuelga
el kernel.

El registro no tiene contraseñas ni claves, pero sí el nombre de tu red Wi-Fi y, si no la
encuentra, los de las redes de alrededor. Por eso hace falta la clave para leerlo.

## Toda la configuración

Está en `settings.txt`, en la raíz de la tarjeta, con un parámetro en cada línea. Las líneas que empiezan
con `#` son comentarios. El archivo se puede cambiar en "Settings", en la página de administración, con
[`make settings`](#cambiar-la-configuración) o en la tarjeta.

| Parámetro          | Qué es                                               | Si no está                    |
| ------------------ | ---------------------------------------------------- | ----------------------------- |
| `wifi.country`     | País, con dos letras, como `ES`                      | Obligatorio                   |
| `wifi.ssid`        | Nombre de la red Wi-Fi                               | Obligatorio                   |
| `wifi.password`    | Su contraseña                                        | Obligatorio                   |
| `net.hostname`     | Nombre en la red, sin `.local`                       | `zeroos`                      |
| `net.address`      | Dirección IP fija, como `192.168.1.50/24`            | La da el router               |
| `net.gateway`      | El router, con una dirección fija                    | Solo llega a su propia red    |
| `net.dns`          | Servidor de nombres, con una dirección fija          | El router                     |
| `time.ntp`         | Servidor de la hora                                  | `pool.ntp.org`                |
| `time.zone`        | Zona horaria, como `Europe/Madrid`                   | La del país, o UTC            |
| `programs.startup` | Programas que arrancan con la placa, en orden        | Todos los de `programs`       |
| `programs.network` | Cuáles esperan a la red para arrancar                | No espera ninguno             |
| `programs.time`    | Cuáles esperan a la fecha y la hora                  | No espera ninguno             |
| `programs.delay`   | Segundos después del anterior, como `web:5`          | Sin retardo                   |
| `update.key`       | Clave del ordenador                                  | Nada va desde el ordenador    |
| `admin.user`       | Usuario de la página de administración               | No hay página                 |
| `admin.password`   | Su contraseña, de 8 a 64 caracteres                  | No hay página                 |
| `admin.port`       | Puerto de la página y del ordenador                  | 88                            |
| `serial.colors`    | `yes`: colores en el puerto serie                    | `no`                          |

`admin.user` y `admin.password` van juntos: con solo uno de los dos, la configuración no es válida.

## Red

El kernel identifica el chip, arranca su firmware y muestra la versión y la dirección MAC.
Después se conecta a la red que diga el archivo `settings.txt` de la raíz de la microSD, y se
vuelve a conectar si se corta.

El país (`wifi.country`) decide los canales y la potencia con que puede emitir. La
contraseña queda **sin cifrar**: la puede leer quien tenga la tarjeta, pero no los programas.
Si puedes, usa una red de invitados.

Si no hay `settings.txt`, o no encuentra la red, hace una lista de las redes de 2,4 GHz que
encuentra, de más fuerte a más débil. Para buscarlas solo escucha: no emite nada.

La red debe aceptar WPA2 con contraseña (WPA2 o WPA2/3) y cifrado AES. No funciona con las
que son solo WPA3, las abiertas ni las de nombre oculto.

### Nombre y dirección

Una vez conectada, la placa pide una dirección IP al router (DHCP) y la muestra en la pantalla. También
se puede llegar a ella por el nombre, desde cualquier ordenador de la misma red:

    ping zeroos.local

Para elegir otro nombre, con letras sin acentos, números y guiones, añádelo a `settings.txt`. Con este,
la placa es `cocina.local`:

    net.hostname=cocina

Si tienes más de una placa, pon un nombre propio a cada una. Si el nombre ya está cogido, la placa lo
dice en los mensajes y le añade un número: `zeroos-2.local`. En la lista de dispositivos del router sale
con el nombre de la configuración.

Para los nombres que terminan en `.local` no hay que preparar nada: quien busca uno lo pregunta a toda
la red, y la placa responde (mDNS). Saben hacerlo Windows, macOS, iOS, las versiones recientes de
Android y la mayoría de distribuciones de Linux; en Linux hace falta Avahi, o systemd-resolved con mDNS
activado. Los navegadores instalados con Flatpak no pueden usar Avahi: si no encuentran el nombre, usa la
dirección. La placa, en cambio, no busca estos nombres: los programas que se conectan a otro aparato de
la red necesitan su dirección.

La placa solo responde en el puerto de la [página de administración](#página-de-administración), el 88, y en
los que abren los programas. Sin usuario y contraseña ni `update.key`, ni siquiera en ese.

Si quieres que la dirección sea siempre la misma, resérvala en el router o añádela al
`settings.txt`:

    net.address=192.168.1.50/24
    net.gateway=192.168.1.1

El `/24` dice qué parte de la dirección es de la red; si no está, vale 24. El `net.gateway`
es la puerta de enlace, casi siempre el router. Elige una dirección que el router no dé a
nadie. Antes de usarla, la placa pregunta durante unos segundos si ya la tiene alguien; si
es así, no la usa y lo vuelve a mirar cada minuto. Con una dirección fija, los nombres de
internet los pregunta al gateway; si quieres otro servidor, añade `net.dns=1.1.1.1`, por
ejemplo.

Muchas redes de invitados no dejan que los dispositivos se vean entre ellos: la placa tiene
dirección, pero no se llega a ella ni por el nombre ni con el ping. No responde a los pings de más de 1472 bytes, que llegan
a trozos.

La placa no tiene reloj propio. Cuando tiene dirección, pide la hora a un servidor (NTP) y
muestra la fecha y la hora. Las vuelve a ajustar cada 6 horas. El servidor y la zona horaria
se pueden elegir en `settings.txt`:

    time.ntp=pool.ntp.org
    time.zone=Europe/Madrid

`time.ntp` es un nombre o una dirección IP. Si no está, usa `pool.ntp.org`, un grupo de
servidores públicos. `time.zone` es un nombre de la [lista
habitual](https://en.wikipedia.org/wiki/List_of_tz_database_time_zones), y ya incluye el
cambio de verano. Si no está, vale la hora central europea si el país la usa (para ES, la de
la península; para Canarias, pon `Atlantic/Canary`); si no, UTC.

La hora no va cifrada: no sirve para nada que dependa de que sea segura. Las reglas de las
zonas están en `src/timezones.txt`; si un país las cambia, `make timezones` actualiza el
archivo con las de tu ordenador.

El chip necesita unos archivos, que debe encontrar en la carpeta `system/wifi` de la microSD.
`make sdcard` los descarga del repositorio de Raspberry Pi OS; son de Broadcom y no forman
parte de este proyecto. La Zero 2 W se ha fabricado con dos chips, y la misma tarjeta sirve para los
dos:

| Chip                | En el registro, como detalle   | Archivos              |
| ------------------- | ------------------------------ | --------------------- |
| 43436 o 43436P      | `chip 43430, revision 2`       | `brcmfmac43436-sdio`  |
| 43436S              | `chip 43430, revision 1`       | `brcmfmac43436s-sdio` |

El 43436S **todavía no se ha probado en ninguna placa**: los archivos se eligen como lo hace Raspberry Pi OS,
y el resto es igual. Con cualquier otro chip el registro dice `firmware: unknown chip`, y funciona todo menos la red.

## Compilar y probar

| Orden            | Qué hace                                                                   |
| ---------------- | -------------------------------------------------------------------------- |
| `make`           | Compila el kernel, `build/kernel8.img`, los programas y los ejemplos       |
| `make sdcard`    | Deja en `build/sdcard` todo lo que va en la tarjeta                        |
| `make qemu`      | Lo ejecuta en el emulador QEMU (para salir: Ctrl-A y después X)            |
| `make test`      | Prueba el kernel en el ordenador y en el emulador                          |
| `make key`       | Crea la clave de las actualizaciones, o la muestra                         |
| `make update`    | Envía el kernel, los programas y los ejemplos a la placa                   |
| `make settings`  | Envía la configuración                                                     |
| `make programs`  | Muestra los programas de la placa, y los arranca, los detiene o los borra  |
| `make files`     | Muestra lo que han guardado los programas, y lo baja, lo envía o lo borra  |
| `make watch`     | Muestra los mensajes de la placa a medida que salen, en colores            |
| `make logs`      | Descarga los registros                                                     |
| `make restart`   | Reinicia la placa                                                          |
| `make objdump`   | Desensambla el kernel                                                      |
| `make timezones` | Actualiza las reglas de las zonas horarias                                 |
| `make clean`     | Borra todo lo compilado, también `build/sdcard` con tu configuración       |

`make qemu` crea una tarjeta de prueba, `build/sd.img`, y para ello necesita `sfdisk`, `mkfs.fat`
(paquete dosfstools) y `mcopy` (paquete mtools). Sin escritorio, añade `QEMU_DISPLAY=none`. El emulador
no tiene el chip Wi-Fi, y sale `the chip does not answer`: allí no hay red.

`make test` necesita lo mismo, y tarda menos de un minuto. Primero prueba en el ordenador las partes
del kernel que pueden funcionar en él: fechas, tareas programadas, configuración, cifrado,
actualizaciones, la tarjeta (también con cortes de corriente y tarjetas dañadas) y la red, con dos
placas unidas por un cable que pierde datos. Después arranca el kernel entero en el emulador: con
programas que fallan, con una configuración equivocada y sin tarjeta. Para hacer solo algunas de las
pruebas: `make test ONLY=card`.

## El kernel por dentro

Arranca directamente sobre el hardware, sin ningún otro sistema debajo, y no usa ningún crate externo.

### Archivos del código

**Arranque**

| Archivo            | Qué hace                                                     |
| ------------------ | ------------------------------------------------------------ |
| `src/boot.s`       | Entrada de todos los núcleos, EL2→EL1, pila, .bss, vectores  |
| `src/main.rs`      | `kernel_main`, las tareas, excepciones y panics              |
| `src/smp.rs`       | Arranque y parada de los núcleos 1-3                         |
| `linker.ld`        | Mapa de memoria (kernel en 0x80000)                          |

**Memoria y tareas**

| Archivo            | Qué hace                                                     |
| ------------------ | ------------------------------------------------------------ |
| `src/mmu.rs`       | Tablas de páginas, permisos y cachés                         |
| `src/heap.rs`      | Memoria dinámica                                             |
| `src/sched.rs`     | Planificador de tareas                                       |
| `src/lock.rs`      | Exclusión mutua entre núcleos y entre tareas                 |
| `src/irq.rs`       | Controladores de interrupciones y despacho                   |
| `src/timer.rs`     | Interrupción periódica, esperas y tiempo encendida           |

**Programas**

| Archivo            | Qué hace                                                     |
| ------------------ | ------------------------------------------------------------ |
| `src/process.rs`   | Ejecución de programas y llamadas al kernel                  |
| `src/programs.rs`  | Arrancar y detener los programas                             |
| `src/space.rs`     | Memoria que ve cada programa                                 |
| `src/elf.rs`       | Lectura de ejecutables ELF                                   |
| `src/data.rs`      | Lo que pueden hacer los programas con la tarjeta             |
| `programs/`        | Los programas y su biblioteca                                |
| `examples/`        | Programas de ejemplo                                         |
| `tests/`           | Pruebas del kernel: "make test"                              |

**Tarjeta microSD**

| Archivo            | Qué hace                                                     |
| ------------------ | ------------------------------------------------------------ |
| `src/sd.rs`        | Lectura y escritura de bloques de la microSD                 |
| `src/sdhost.rs`    | Controlador de la microSD                                    |
| `src/fat.rs`       | Lectura y sustitución de archivos en FAT32                   |
| `src/fat/write.rs` | Crear archivos FAT32, cambiar su tamaño y borrarlos          |

**Red**

| Archivo            | Qué hace                                                     |
| ------------------ | ------------------------------------------------------------ |
| `src/chip.rs`      | Identificación y arranque del chip Wi-Fi                     |
| `src/emmc.rs`      | Controlador del chip Wi-Fi                                   |
| `src/sdio.rs`      | Comunicación con dispositivos SDIO                           |
| `src/wifi.rs`      | Órdenes al firmware del chip Wi-Fi                           |
| `src/scan.rs`      | Lectura de las redes Wi-Fi encontradas                       |
| `src/wpa.rs`       | Negociación de claves con la red Wi-Fi (WPA2)                |
| `src/link.rs`      | Estado de la conexión Wi-Fi y búsquedas de redes             |
| `src/net.rs`       | Red: ARP, IPv4 y respuesta a los pings                       |
| `src/dhcp.rs`      | Petición y renovación de la dirección IP                     |
| `src/mdns.rs`      | Nombre de la placa en la red local, `zeroos.local`           |
| `src/dns.rs`       | Búsqueda de la dirección de un nombre de internet            |
| `src/tcp.rs`       | Conexiones TCP                                               |
| `src/socket.rs`    | Conexiones de red de los programas                           |
| `src/crypto.rs`    | SHA-1, SHA-256, HMAC, PBKDF2 y AES                           |
| `src/random.rs`    | Generador de números aleatorios del chip                     |

**Configuración y hora**

| Archivo            | Qué hace                                                     |
| ------------------ | ------------------------------------------------------------ |
| `src/settings.rs`  | Lectura de `settings.txt`                                    |
| `src/settings/`    | Las líneas de `settings.txt`, también para el ordenador      |
| `src/clock.rs`     | Fecha y hora                                                 |
| `src/ntp.rs`       | Petición de la hora a un servidor de internet                |
| `src/zone.rs`      | Zonas horarias y horario de verano                           |
| `src/cron.rs`      | Lo que se hace a ciertas horas                               |
| `src/cron/`        | Cuándo toca, como en `crontab.txt`                           |
| `src/timezones.txt` | Reglas de las zonas horarias                                 |

**Administración**

| Archivo            | Qué hace                                                     |
| ------------------ | ------------------------------------------------------------ |
| `src/admin.rs`     | Puerto para administrar la placa: la página y el ordenador   |
| `src/admin/`       | Lo que pueden pedir la página y el ordenador, y los archivos |
| `src/admin/app/`   | Código de la página, un archivo por sección                  |
| `src/update.rs`    | Firma y cifrado de las actualizaciones                       |
| `src/trial.rs`     | Prueba de otro kernel o de otra configuración                |
| `tools/board.rs`   | Ordenador: actualización, configuración, programas, registro |

**Mensajes y errores**

| Archivo            | Qué hace                                                     |
| ------------------ | ------------------------------------------------------------ |
| `src/console.rs`   | Mensajes con su nivel, a la pantalla, la UART y el registro  |
| `src/log.rs`       | Registro en la microSD, en varios archivos                   |
| `src/screen.rs`    | Pantalla de texto por HDMI                                   |
| `src/uart.rs`      | Puerto serie PL011                                           |
| `src/fatal.rs`     | Guardar los errores que detienen el kernel, y reiniciar      |
| `src/hang.rs`      | Darse cuenta de que el kernel se ha colgado                  |
| `src/restart.rs`   | Reinicio de la placa y su watchdog                           |

**Pines y chip**

| Archivo            | Qué hace                                                     |
| ------------------ | ------------------------------------------------------------ |
| `src/gpio.rs`      | Pines y LED                                                  |
| `src/pins.rs`      | Pines del conector para los programas                        |
| `src/i2c.rs`       | Aparatos I2C para los programas                              |
| `src/mailbox.rs`   | Peticiones al firmware de la GPU                             |
| `src/mmio.rs`      | Acceso a los registros del chip                              |
| `sd/config.txt`    | Configuración del firmware                                   |

La MMU hace un mapa de identidad: código solo ejecutable, constantes solo de lectura y datos
no ejecutables. La dirección 0 y la página de debajo de la pila no están mapeadas, de modo
que los punteros nulos y los desbordamientos de pila provocan una excepción.

Un error fatal del kernel en cualquier núcleo detiene los demás y, a los 10 segundos, reinicia
la placa (véase [Registro](#registro)). Un error de un programa solo detiene ese programa.

### Tareas

    let nombre = String::from("mundo");
    let creada = sched::spawn("saludo", move || {
        for _ in 0..3 {
            println!("hola, {nombre}");
            sched::sleep_ms(100);
        }
    });

Una tarea acaba cuando la función retorna, y entonces se libera su memoria. No hay ningún
límite fijo: cada una gasta 16 KiB de pila, y `spawn` devuelve `false` si no hay memoria
suficiente. Se reparten entre los cuatro núcleos, y el timer les quita el turno cada 10 ms si
no lo ceden antes con `sched::sleep_ms` o `sched::yield_now`.

Como una tarea se puede interrumpir y continuar en otro núcleo en cualquier momento, los
datos compartidos se deben proteger:

- Con atómicos o `Lock`, si la operación es corta. Dentro de `Lock::with` no se puede dormir
  ni ceder el turno.
- Con `Mutex`, si es larga. Quien espera duerme, y solo sirve desde tareas.

### Memoria dinámica

`Box`, `Vec`, `String`, `format!` y el resto del crate `alloc` funcionan desde cualquier
tarea y núcleo:

    use alloc::{format, vec::Vec};

Usa toda la RAM libre a partir de los 2 MiB. Cada petición ocupa una potencia de dos, de 32
bytes a 128 MiB: pedir 5 KiB gasta 8. Si no hay memoria suficiente, el kernel se detiene con un
error; para evitarlo existe `Vec::try_reserve`.

La memoria que se comparta con la GPU o el DMA (que no ven las cachés del ARM) se deberá
limpiar o invalidar explícitamente.

### Archivos de la microSD

    for entrada in fat::list("/")? {
        println!("{} ({} bytes)", entrada.name, entrada.size);
    }
    let datos: Vec<u8> = fat::read("/carpeta/archivo.txt")?;

Usa la primera partición FAT32, admite nombres largos y no distingue mayúsculas de
minúsculas. Hay que llamar antes a `fat::mount`, y todo ello solo funciona desde tareas.
`read` carga el archivo entero en memoria; para leerlo a trozos existe `fat::open`.

Hay varias maneras de escribir. `fat::replace` sustituye el contenido de un archivo por otro
de exactamente el mismo tamaño, sin tocar la estructura del sistema de archivos.
`fat::write` crea un archivo, o lo sustituye por otro de cualquier tamaño: el contenido
nuevo se escribe en espacio libre y solo después ocupa el lugar del antiguo, de modo que, si
se corta la corriente, siempre hay un archivo entero, el antiguo o el nuevo. `fat::append`
alarga un archivo, `fat::remove` lo borra y `fat::create_directory` crea una carpeta. Todas
comprueban lo que escriben. Un archivo abierto ya no se puede leer cuando se sustituye o se
borra.

Los programas solo pueden escribir en su carpeta, dentro de `data`, y no pueden leerlo todo: como
pueden usar la red, el kernel no les deja abrir lo que han guardado los demás programas, ni nada
que pueda revelar la contraseña de la Wi-Fi o la clave de las actualizaciones. Es decir, la carpeta
`system`, los archivos y las carpetas que empiezan por un punto (como la papelera que algunos
ordenadores dejan en la tarjeta) y los archivos que se llaman `settings.txt` o `wifi.txt`, en
cualquier carpeta. Si guardas en la tarjeta una copia de la configuración con otro nombre, los
programas la podrán leer.

## Licencia

ZeroOS tiene la [licencia MIT](LICENSE): cualquiera lo puede usar, modificar y compartir, también en productos
comerciales, mientras se mantengan el aviso de copyright y la licencia. Se da sin ninguna garantía.

Estas partes están hechas por otros, y tienen sus propias licencias:

- La fuente de la pantalla es [Spleen](https://github.com/fcambus/spleen) 8x16 2.3.0, de Frederic Cambus,
  con licencia BSD de 2 cláusulas (véase `font/LICENSE`).
- El firmware de la placa y el del chip Wi-Fi, que descarga `make sdcard`, son de Raspberry Pi y de
  Broadcom. No forman parte de este proyecto.
