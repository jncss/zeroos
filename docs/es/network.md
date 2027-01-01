# Red

[ZeroOS](../../README.es.md) · [English](../en/network.md) · [Català](../ca/network.md) · **Español**

El kernel identifica el chip, arranca su firmware y muestra la versión y la dirección MAC.
Después se conecta a la red que diga el archivo `settings.txt` de la raíz de la microSD, y se
vuelve a conectar si se corta.

El país (`wifi.country`) decide los canales y la potencia con que puede emitir. La
contraseña queda **sin cifrar**: la puede leer quien tenga la tarjeta, pero no los programas.
Si puedes, usa una red de invitados.

Puede haber una segunda red, con `wifi.ssid2` y `wifi.password2`: si cambia el router, o su contraseña,
todavía se puede llegar a la placa por ella. Siempre prueba antes la primera, y la segunda solo si no se
puede conectar. Entonces se queda en la segunda hasta que se corta la conexión o la placa se reinicia. En
la segunda red la dirección la da siempre el router, porque una fija quizá no serviría allí: se puede
llegar por el nombre. El apartado "Wi-Fi" de la página dice cuál usa.

Si no hay `settings.txt`, o no encuentra la red, hace una lista de las redes de 2,4 GHz que
encuentra, de más fuerte a más débil. Para buscarlas solo escucha: no emite nada.

La red debe aceptar WPA2 con contraseña (WPA2 o WPA2/3) y cifrado AES. No funciona con las
que son solo WPA3, las abiertas ni las de nombre oculto.

## Nombre y dirección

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
dirección. La placa, en cambio, no busca estos nombres, salvo el suyo: los programas que se conectan a otro aparato de
la red necesitan su dirección.

La placa solo responde en el puerto de la [página de administración](administration.md), el 88, y en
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

La hora no va cifrada: no sirve para nada que dependa de que sea segura. Las conexiones `https` de los
programas la usan, para saber si los certificados han [caducado](programs.md). Las reglas de las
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
