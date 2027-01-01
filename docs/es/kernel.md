# El kernel por dentro

[ZeroOS](../../README.es.md) · [English](../en/kernel.md) · [Català](../ca/kernel.md) · **Español**

El kernel arranca directamente sobre el hardware, sin ningún otro sistema debajo, y no usa ningún crate externo.

## Archivos del código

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
| `src/origins.rs`   | Dónde estaban antes los programas, para devolverlos          |
| `src/space.rs`     | Memoria que ve cada programa                                 |
| `src/elf.rs`       | Lectura de ejecutables ELF                                   |
| `src/data.rs`      | Lo que pueden hacer los programas con la tarjeta             |
| `programs/`        | La biblioteca de los programas                                |
| `examples/`        | Programas de ejemplo                                         |
| `tests/`           | Pruebas del kernel: "make test"                              |

**Tarjeta microSD**

| Archivo            | Qué hace                                                     |
| ------------------ | ------------------------------------------------------------ |
| `src/sd.rs`        | Lectura y escritura de bloques de la microSD                 |
| `src/sdhost.rs`    | Controlador de la microSD                                    |
| `src/fat.rs`       | Lectura y sustitución de archivos en FAT32                   |
| `src/fat/write.rs` | Crear archivos FAT32, cambiar su tamaño y borrarlos          |
| `src/fat/edit.rs`  | Archivos FAT32 que se cambian a trozos, entre varios         |
| `src/file.rs`      | Archivos para las bases de datos, con el motor de los programas |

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
| `src/cable.rs`     | Cable de red del emulador, para las pruebas                  |
| `src/net.rs`       | Red: ARP, IPv4 y respuesta a los pings                       |
| `src/dhcp.rs`      | Petición y renovación de la dirección IP                     |
| `src/mdns.rs`      | Nombre de la placa en la red local, `zeroos.local`           |
| `src/dns.rs`       | Búsqueda de la dirección de un nombre de internet            |
| `src/probe.rs`     | Pings a otros, y quién hay en la red local                   |
| `src/services.rs`  | Lo que ofrecen los aparatos de la red                        |
| `src/tcp.rs`       | Conexiones TCP                                               |
| `src/socket.rs`    | Conexiones de red de los programas                           |
| `src/wake.rs`      | Encender los ordenadores de la red local                     |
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
| `tools/zboard.rs`  | Ordenador: actualización, configuración, programas, registro |
| `tools/authorities.rs` | Hace la lista de autoridades en las que confían los programas |
| `tools/template/`  | Archivos de un programa nuevo, para `zboard new`             |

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
| `src/spi.rs`       | Aparatos SPI para los programas                              |
| `src/pwm.rs`       | Pines que suben y bajan solos (PWM)                          |
| `src/mailbox.rs`   | Peticiones al firmware de la GPU                             |
| `src/mmio.rs`      | Acceso a los registros del chip                              |
| `sd/config.txt`    | Configuración del firmware                                   |

La MMU hace un mapa de identidad: código solo ejecutable, constantes solo de lectura y datos
no ejecutables. La dirección 0 y la página de debajo de la pila no están mapeadas, de modo
que los punteros nulos y los desbordamientos de pila provocan una excepción.

Un error fatal del kernel en cualquier núcleo detiene los demás y, a los 10 segundos, reinicia
la placa (véase [Registro](log.md)). Un error de un programa solo detiene ese programa.

## Tareas

    let nombre = String::from("mundo");
    let creada = sched::spawn("saludo", move || {
        for _ in 0..3 {
            println!("hola, {nombre}");
            sched::sleep_ms(100);
        }
    });

Una tarea acaba cuando la función retorna, y entonces se libera su memoria. No hay ningún
límite fijo: cada una gasta 64 KiB de pila, y `spawn` devuelve `false` si no hay memoria
suficiente. Se reparten entre los cuatro núcleos, y el timer les quita el turno cada 10 ms si
no lo ceden antes con `sched::sleep_ms` o `sched::yield_now`.

Como una tarea se puede interrumpir y continuar en otro núcleo en cualquier momento, los
datos compartidos se deben proteger:

- Con atómicos o `Lock`, si la operación es corta. Dentro de `Lock::with` no se puede dormir
  ni ceder el turno.
- Con `Mutex`, si es larga. Quien espera duerme, y solo sirve desde tareas.

## Memoria dinámica

`Box`, `Vec`, `String`, `format!` y el resto del crate `alloc` funcionan desde cualquier
tarea y núcleo:

    use alloc::{format, vec::Vec};

Usa toda la RAM libre a partir de los 2 MiB. Cada petición ocupa una potencia de dos, de 32
bytes a 128 MiB: pedir 5 KiB gasta 8. Si no hay memoria suficiente, el kernel se detiene con un
error; para evitarlo existe `Vec::try_reserve`.

La memoria que se comparta con la GPU o el DMA (que no ven las cachés del ARM) se deberá
limpiar o invalidar explícitamente.

## Archivos de la microSD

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
