# Desde el ordenador

[ZeroOS](../../README.es.md) · [English](../en/computer.md) · [Català](../ca/computer.md) · **Español**

Lo que hace la [página de administración](administration.md) también se puede hacer con `make`, desde la
carpeta del proyecto. La clave de `make key` demuestra que eres tú. Las órdenes van a `zeroos.local`: si la placa tiene otro nombre, o el ordenador
no la encuentra por el nombre, añade `BOARD` con el nombre o la dirección:

    make logs BOARD=192.168.1.50

Para no escribirlo cada vez, `export BOARD=192.168.1.50` la deja elegida en ese terminal. Las órdenes
van por el mismo puerto que la página, aunque no la haya. Si `admin.port` no es 88, hay que decirlo:
`BOARD=zeroos.local:8080`.

Con varias placas, ponle un nombre propio a cada una, con `net.hostname`. Si una tiene otra clave, añade su
archivo: `make update BOARD=cocina.local KEY=cocina.key`.

## Actualizar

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

La tarjeta tiene dos kernels, `system/kernel-a.img` y `system/kernel-b.img`, de 1,5 MiB cada
uno. El nuevo se escribe siempre en el lugar del que no se usa, de modo que la placa puede
arrancar aunque se corte la corriente. Si el kernel nuevo se cuelga, el watchdog del chip
reinicia la placa antes de 15 segundos con el anterior; si no se confirma, la placa vuelve a
él sola al cabo de 3 minutos. Si se cuelga antes de activar el watchdog, desenchufa la placa
y vuelve a enchufarla.

Las tarjetas hechas antes del 2027-01-02 tienen 1 MiB para cada kernel. La placa lo amplía sola, uno
de los dos en cada una de las actualizaciones siguientes, si hay sitio en la tarjeta. Para enviarle
un kernel de más de 1 MiB, antes tiene que tener uno que sepa hacerlo.

Solo puede actualizar la placa quien tenga la clave: cada actualización va firmada y no se
puede repetir. No va cifrada, pero ni el kernel ni los programas tienen nada secreto. Como
la contraseña, la clave la puede leer quien tenga la tarjeta. Sin `update.key` en
`settings.txt`, la placa no acepta actualizaciones.

Los programas que ya no están en el proyecto no se borran de la tarjeta: mira
[Programas de la placa](#programas-de-la-placa). El firmware hay que seguir copiándolo a mano.

## Programas de la placa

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
`programs.startup`. Lo que escriben los programas está en el [registro](log.md), y también se
puede ver a medida que sale:

    make watch

Empieza por los últimos mensajes y sigue hasta que se pulsa Ctrl+C, aunque la placa se reinicie.
Son los de la pantalla: también están los del kernel.

Para borrar programas de la tarjeta, cuando están detenidos:

    make programs REMOVE="led web"

También se quitan de `programs.startup` y de los demás parámetros. Lo que han guardado se queda: mira
[Archivos de los programas](#archivos-de-los-programas).

Para reiniciar toda la placa, usa `make restart`.

## Archivos de los programas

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

## Cambiar la configuración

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
