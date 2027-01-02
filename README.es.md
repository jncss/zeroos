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
  archivos, bases de datos, red, HTTPS, páginas web, pines, I2C, SPI y fecha y hora, y hay un ejemplo breve de cada cosa.
  También se pueden hacer en Go, con [zeroos-go](https://github.com/jncss/zeroos-go/blob/main/README.es.md),
  y en Lua, con [zeroos-lua](https://github.com/jncss/zeroos-lua/blob/main/README.es.md).
- **Servicios.** Hay programas ya hechos para los demás aparatos de casa, como un servidor MQTT o una carpeta de red, en un proyecto
  aparte, [zeroos-services](https://github.com/jncss/zeroos-services/blob/main/README.es.md): en la placa solo pones los que quieres.
- **Página de administración.** El estado de la placa, los programas, los archivos, el Wi-Fi, la
  configuración, las actualizaciones y los registros, desde cualquier navegador, con usuario y
  contraseña.
- **Tareas programadas.** Pone en marcha y detiene programas, o se reinicia, a las horas que elijas, como
  el cron de Linux pero sin tener que saber cómo se escribe.
- **Actualizaciones por red.** El kernel, los programas y la configuración se cambian sin sacar la
  tarjeta. Un kernel nuevo o una configuración nueva primero se prueban: si la placa no vuelve a la
  red, recupera sola los anteriores.
- **Red.** Wi-Fi de 2,4 GHz con WPA2, una segunda red para cuando falle la primera, dirección
  automática o fija, un nombre como `zeroos.local`, y hora de internet. Los programas se pueden
  conectar a servidores y hacer de servidor.
- **Se cuida sola.** Guarda un registro en la tarjeta, se reinicia después de un error fatal o si se
  cuelga, y está hecha para que un corte de corriente no deje archivos a medias.
- **Pantalla.** Los mensajes salen por HDMI, en colores, y por el puerto serie, pero no hacen falta ni una ni otro.

Lo que no tiene: USB, Bluetooth, sonido ni gráficos para los programas. Solo funciona en la Zero 2 W, y su
página no va cifrada: es para una red de confianza.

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
   el nombre `zeroos`. Véase [Nombre y dirección](docs/es/network.md#nombre-y-dirección).

Si la placa no llega a la red, sus mensajes dicen por qué: en la pantalla o, si no la hay, por el
[puerto serie](docs/es/log.md#consola-serie-opcional).

A partir de aquí, la tarjeta se puede quedar en la placa: los programas, la configuración y las
versiones nuevas van por la [página de administración](docs/es/administration.md) o
[desde el ordenador](docs/es/computer.md).

La tarjeta queda ordenada así:

    bootcode.bin, start.elf, fixup.dat, config.txt   la placa los quiere aquí
    tryboot.txt                                      para probar otro kernel
    settings.txt                                     tu configuración
    crontab.txt                                      lo que se hace a ciertas horas, si hay algo
    programs/                                        tus programas
    examples/                                        programas que no se arrancan, y sus fuentes en src
    data/                                            lo que guardan los programas
    shared/                                          archivos para todos los programas, y para los ordenadores con un servicio
    tmp/                                             lo que no tienen que conservar: se vacía en cada arranque
    system/                                          el kernel, sus archivos y los registros

## Documentación

| Tema                                                  | Qué hay                                                                                               |
| ----------------------------------------------------- | ----------------------------------------------------------------------------------------------------- |
| [Programas](docs/es/programs.md)                      | Arrancarlos, escribirlos y qué pueden hacer: archivos, red, pines, I2C, SPI, hora                     |
| [Bases de datos](docs/es/databases.md)                | Guardar registros en tablas, y buscarlos                                                              |
| [Programas propios](docs/es/projects.md)              | Hacerlos con VSCode, sin este proyecto, y para varias placas                                          |
| [Página de administración](docs/es/administration.md) | La página web, sección por sección, y cómo está protegida                                             |
| [Tareas programadas](docs/es/schedule.md)             | Lo que la placa hace sola a ciertas horas                                                             |
| [Desde el ordenador](docs/es/computer.md)             | Todo lo que se puede hacer con `make`: actualizaciones, programas, archivos, configuración, registros |
| [Registro](docs/es/log.md)                            | Los mensajes, lo que se guarda en la tarjeta y el puerto serie                                        |
| [Toda la configuración](docs/es/settings.md)          | Qué se puede escribir en `settings.txt`                                                               |
| [Red](docs/es/network.md)                             | Wi-Fi, nombre, dirección, hora, y qué pueden hacer con ello los programas                             |
| [Compilar y probar](docs/es/building.md)              | Los comandos de `make`, el emulador y las pruebas                                                     |
| [El kernel por dentro](docs/es/kernel.md)             | Cómo funciona por dentro, y qué hace cada archivo del código                                          |

## Licencia

ZeroOS tiene la [licencia MIT](LICENSE): cualquiera lo puede usar, modificar y compartir, también en productos
comerciales, mientras se mantengan el aviso de copyright y la licencia. Se da sin ninguna garantía.

Estas partes están hechas por otros, y tienen sus propias licencias:

- La fuente de la pantalla es [Spleen](https://github.com/fcambus/spleen) 8x16 2.3.0, de Frederic Cambus,
  con licencia BSD de 2 cláusulas (véase `font/LICENSE`).
- El firmware de la placa y el del chip Wi-Fi, que descarga `make sdcard`, son de Raspberry Pi y de
  Broadcom. No forman parte de este proyecto.
