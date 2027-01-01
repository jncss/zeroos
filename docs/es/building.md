# Compilar y probar

[ZeroOS](../../README.es.md) · [English](../en/building.md) · [Català](../ca/building.md) · **Español**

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
| `make authorities` | Actualiza las autoridades en las que confían los programas para `https` |
| `make timezones` | Actualiza las reglas de las zonas horarias                                 |
| `make clean`     | Borra todo lo compilado, también `build/sdcard` con tu configuración       |

`make` también muestra cuánto ocupa el kernel del 1,5 MiB que tiene en la tarjeta. A partir de 1300 KiB
avisa, y un kernel que no cabe ni se envía ni se pone en ninguna tarjeta.

El núcleo lleva la página de administración comprimida, y para compilarlo hace falta `gzip`.

`make qemu` crea una tarjeta de prueba, `build/sd.img`, y para ello necesita `sfdisk`, `mkfs.fat`
(paquete dosfstools) y `mcopy` (paquete mtools). Sin escritorio, añade `QEMU_DISPLAY=none`. El emulador
no tiene el chip Wi-Fi, y sale `the chip does not answer`: allí no hay red.

`make test` necesita lo mismo, y tarda cerca de un minuto. Primero prueba en el ordenador
las partes del kernel que pueden funcionar en él: fechas, tareas programadas, configuración,
cifrado, actualizaciones, la tarjeta (también con cortes de corriente y tarjetas dañadas) y la red,
con dos placas unidas por un cable que pierde datos. Después prueba lo que usan los programas para
conectarse a otros (MQTT, web y conexiones cifradas), con servidores inventados y conexiones
grabadas con OpenSSL, y el programa del ordenador, con placas inventadas.

Al final arranca el kernel entero en el emulador: con programas que fallan, con uno hecho fuera del
proyecto, con una configuración equivocada y sin tarjeta. En algunas de estas pruebas el kernel
tiene red, con un cable y un router inventados en lugar del Wi-Fi: programas que se conectan a otros
o que esperan visitas, `zboard` cambiando programas, archivos, configuración y kernel, y la página
de administración en un navegador. También desenchufan la placa mientras prueba algo. El navegador
tiene que ser Chrome o Chromium; si no lo hay, esa prueba se salta. Nada de esto necesita la red
real, ni toca ninguna placa real.

Para hacer solo algunas de las pruebas: `make test ONLY=card`. El Wi-Fi en sí solo se puede probar
en una placa.
