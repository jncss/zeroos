# Registro

[ZeroOS](../../README.es.md) · [English](../en/log.md) · [Català](../ca/log.md) · **Español**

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
la [página de administración](administration.md), «Console» los muestra a medida que salen y «Logs», los de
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

## Consola serie (opcional)

Los mensajes también salen por la UART a 115200 baudios, con el formato del [registro](log.md). Hace falta un
adaptador USB-serie **de 3,3 V** (5 V pueden dañar la placa):

| Adaptador | Raspberry Pi     |
|-----------|------------------|
| GND       | pin 6 (GND)      |
| RX        | pin 8 (GPIO 14)  |
| TX        | pin 10 (GPIO 15) |

Para abrirla, por ejemplo: `picocom -b 115200 /dev/ttyUSB0`.

Si la placa no llega a la red y no hay pantalla, aquí se ve por qué. Con `serial.colors=yes` en la
configuración, los mensajes tienen colores, que no todos los terminales saben mostrar.
