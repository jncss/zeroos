# Página de administración

[ZeroOS](../../README.es.md) · [English](../en/administration.md) · [Català](../ca/administration.md) · **Español**

La placa tiene una página web para administrarla desde cualquier navegador. Para activarla, añade un
usuario y una contraseña, de 8 a 64 caracteres, a `settings.txt`:

    admin.user=admin
    admin.password=...

Después abre `http://zeroos.local:88/`, o lo mismo con la dirección de la placa. Para
otro puerto, del 1 al 49151, está `admin.port`. Sin usuario y contraseña no hay página.

| Apartado | Para qué sirve                                                                            |
| -------- | ----------------------------------------------------------------------------------------- |
| Overview | Estado de la placa: carga, memoria, temperatura, tarjeta, red                             |
| Programs | Ponerlos en marcha, pararlos, añadir, quitar, elegir cuáles arrancan solos y qué pueden usar |
| Schedule | Lo que la placa hace sola a ciertas horas: mira [Tareas programadas](schedule.md) |
| Files    | Subir, bajar, editar, cambiar de nombre, copiar, mover y borrar archivos                  |
| Wi-Fi    | La conexión actual y las redes cercanas                                                   |
| Network  | Diagnóstico, ping, traceroute, nombres, puertos, conexiones y aparatos de la red local    |
| Settings | `settings.txt`, como formulario o como texto                                              |
| Update   | Instalar un kernel y programas                                                            |
| Backup   | Una copia de lo que es tuyo en la tarjeta, en un solo archivo, y recuperarla              |
| Console  | Lo que dice la placa, a medida que sale; «Screen» muestra una copia exacta de su pantalla, también sin monitor |
| Logs     | Los mensajes de cada arranque: todos, solo los problemas o los de un solo origen          |

También puede reiniciar la placa y apagarla; para volver a encenderla, desenchúfala y enchúfala.

Un kernel nuevo y una configuración nueva quedan a prueba, como con `make update`: la placa se
reinicia, y la página los confirma sola si puede volver a entrar. Si no, la placa vuelve a los
anteriores al cabo de 3 minutos. Si cambia la dirección o el puerto, la página da el enlace nuevo,
donde tienes que entrar y pulsar "Keep". Los programas que arrancan solos y lo que pueden usar se guardan sin reiniciar.

Lo que la placa necesita para arrancar se puede leer pero no cambiar en "Files": la carpeta `system`,
los archivos del firmware, `settings.txt`, que se cambia en "Settings", y `crontab.txt`, en "Schedule".

Para mover algo a otra carpeta, pulsa "Move" a su lado, o marca varias cosas en una pantalla ancha y
pulsa "Move" arriba.

Los programas solo funcionan desde `programs`, y en "Files" esa carpeta solo se puede mirar y copiar
archivos de ella. Entran con "Add program", en "Programs"; con "Move to programs", junto a cualquier
archivo `.elf` o `.lua` de otra carpeta; con "Update"; con una copia de seguridad, o desde el ordenador. La placa los
comprueba antes: lo que no es un programa, o es para otra versión de ZeroOS, no entra, y el que ya había
se queda.

La placa recuerda dónde estaba antes un programa: "Move back to /examples", en la carpeta `programs` o en
"Programs", lo devuelve allí, y antes lo para si está en marcha. Si no lo sabe, como con uno que
se haya añadido desde el ordenador, el botón es "Move to another folder", y pregunta a cuál.

"Copy" funciona igual, solo con archivos, y deja el original donde estaba. Si es uno solo, se le puede poner
otro nombre: en la misma carpeta, propone `hello-copy.elf`. La placa hace la copia sola, sin pasar por la
red. Los archivos que la placa necesita para arrancar también se pueden copiar.

Los programas [en Lua](programs.md#en-lua) se pueden cambiar desde aquí. "Edit", en "Programs", abre el texto, y "Save and
restart" lo ejecuta con los cambios. Si el programa tiene carpeta propia, que entra con "Add folder", o con "Move to
programs" junto a cualquier carpeta que tenga un `main.lua`, "Edit" abre la carpeta en "Files": allí se pueden añadir,
cambiar y borrar archivos, menos el `main.lua`, que solo se puede cambiar.

Los archivos de texto de hasta 1 MiB se abren en un editor pulsando su nombre, y "New file" escribe otro. El código sale en
colores: Rust, C, Lua, JavaScript, Python, shell, HTML, CSS, JSON, TOML y YAML, hasta 100 KiB.

Una [base de datos](databases.md), de cualquier tamaño y con cualquier nombre, se abre con sus tablas cuando se pulsa su nombre. Puede
ser la de un programa, en `/data`, o cualquier otra que haya hecho goisam. "New database" crea una sin tablas en la carpeta abierta,
y la abre. Si el nombre no tiene extensión, se le añade `.db`.


- Pulsa el nombre de un campo para ordenar por él, si tiene un índice, y "Filter" para ver solo algunos registros. Se pueden usar
  varios filtros a la vez.
- Pulsa un registro para verlo entero, cambiarlo, copiarlo o borrarlo. Desde ahí también puedes ir al registro al que se
  refiere, y a los que se refieren a él.
- Los registros salen en páginas, y la placa solo lee los de la que se ve: tarda lo mismo con diez registros que con cien
  mil. En una tabla grande, "Count all" dice cuántos hay, y entonces también se puede ir a la última página.
- "Structure" enseña los campos y los índices, para añadirlos, cambiarles el nombre o borrarlos, y para decir a qué tabla se
  refiere un campo. También se crean tablas, se les cambia el nombre, se vacían y se borran.

Mientras tanto, los programas pueden seguir usando la base de datos: se turnan con la página. Cada cambio se guarda en la tarjeta
enseguida, todo o nada, y no se puede deshacer. Si un programa ha cambiado un registro después de que lo abrieras, el tuyo no se guarda
encima. La clave de un registro no se puede cambiar: cópialo, y borra el viejo. Con un registro se van los que se refieren a él en cascada,
5.000 como máximo. Las fechas son en tiempo universal (UTC). De lo que ocupa más de 96 KiB solo se ve una parte, y se queda como está.

La estructura tiene algunos límites. La clave de una tabla y el tipo de un campo se eligen al crearlos, y después no cambian. Un campo que
se refiere a otra tabla necesita un índice, que se añade si no está, y todos sus valores ya tienen que estar en la otra tabla. Con un
campo se van los índices que solo lo tienen a él. Crear un índice en una tabla grande tarda unos segundos, y un programa que mientras
tanto quiera usar la base de datos puede dejar de esperar, al cabo de 10 segundos.

"Rename" y "Remove" están en "Programs", para los que no están en marcha. Un programa con otro nombre conserva
lo que ha guardado, y la configuración y las tareas de "Schedule" cambian con él. Si se borra o se mueve a
otra carpeta, se quita de la configuración, para que la placa no intente arrancarlo, pero sus tareas se
quedan, marcadas con "not on the card".

Si se va la corriente justo mientras se cambia un nombre o se mueve algo, puede quedar con los dos
nombres. No se pierde nada, pero revisa la tarjeta en un ordenador (`fsck.fat` o `chkdsk`) antes de
borrar ninguno.

Los archivos de más de 1 MiB se envían y se copian a trozos, con un nombre acabado en `.part` hasta que están
completos. Cuando se envían, el registro dice cuánto ha tardado, y en qué se ha gastado el tiempo: recibir
los trozos, comprobarlos, escribirlos en la tarjeta o esperar el siguiente. "Cancel" detiene la
transferencia y borra lo que había llegado o se había copiado; si ya había un archivo con ese nombre, se queda como
estaba. Los más pequeños se envían de una vez: el que se está enviando llega, y los siguientes ya no
se envían.

"Network" tiene las herramientas de siempre, usadas desde la placa:

- **Diagnosis** comprueba con un botón la señal de la Wi-Fi, la dirección, el router, internet, los nombres y la hora, y dice
  qué falla y qué se puede hacer. Para hacerlo, mira si responden 1.1.1.1 (Cloudflare) y 8.8.8.8 (Google), y pregunta al servidor de nombres por `example.com`.
- **Speed** mide a qué velocidad van los datos entre la placa y el aparato con el navegador, en los dos sentidos. No es la velocidad de
  la conexión a internet. Si ese aparato también usa la Wi-Fi, se la reparten, y el resultado es más bajo.
- **Ping** dice si alguien responde y cuánto tarda. Muchos aparatos no responden a los pings aunque estén encendidos.
- **Traceroute** enseña los encaminadores que hay hasta un sitio. Los que no responden salen sin nombre.
- **Name lookup** pregunta al servidor de nombres, o a otro, por un nombre o una dirección: sus direcciones, los servidores de
  correo, los textos, etc.
- **Port** dice si un aparato acepta conexiones en un puerto TCP: abierto, cerrado o sin respuesta, que suele querer decir que
  el aparato está apagado o que hay un cortafuegos por medio. Un puerto abierto no dice qué programa lo atiende.
- **Connections** enseña con quién está conectada ahora la placa por TCP, con qué programa y desde cuándo, y los puertos abiertos en la
  placa. Si un programa no lee o no atiende a alguien, lo dice. Las del kernel, como esta página, salen con el nombre "ZeroOS".
- **Devices** pregunta por todas las direcciones de la red local, y así también encuentra los aparatos que no responden a los pings, con su
  dirección MAC y, si se puede saber, el nombre. Pueden faltar móviles dormidos. En una red de más de
  1.024 direcciones solo busca las más cercanas a la placa, y en muchas redes de invitados solo encuentra el router.
- **Services** pregunta a los aparatos qué ofrecen: impresoras, televisores, carpetas compartidas, páginas web... Solo salen los que lo
  anuncian con mDNS, también llamado Bonjour.
- **ARP table** tiene los aparatos con los que la placa ha hablado hace poco.
- **Wake** enciende ordenadores de la red local que están apagados o dormidos (Wake-on-LAN). Añádelos con "Add" mientras están encendidos, porque
  entonces la placa puede encontrar sus direcciones. El ordenador lo tiene que permitir, en la BIOS y en el sistema, y normalmente solo funciona por cable. No
  responde a la señal: si has puesto su dirección IP, la página enseña cuándo responde a los pings. La
  lista está en `computers.txt`, en la raíz de la tarjeta: en cada línea, la dirección MAC, la dirección IP o `-`, y el nombre.
  Para encenderlos a ciertas horas, está [Schedule](schedule.md).

Estas herramientas también encuentran los nombres de otros aparatos que acaban en `.local`. Los tiempos son en milisegundos enteros.

"Backup" descarga en un solo archivo ZIP, que cualquier ordenador puede abrir, lo que elijas: la
configuración, las tareas programadas, los programas, lo que han guardado y, si quieres, la carpeta
`shared` y los demás archivos de la tarjeta, menos `tmp`. Para recuperarlo, suelta el archivo en la misma sección: puedes volver a elegir, y
el archivo se comprueba entero antes de cambiar nada. Un programa que este kernel no puede ejecutar no se recupera, y la página lo dice. Lo que la tarjeta tiene con los mismos nombres se
sustituye, y el resto se queda. La configuración va al final, a prueba si hace falta. El archivo lleva
dentro las contraseñas y la clave, sin cifrar: guárdalo en un lugar seguro.

Para pasar a otra tarjeta, hazla con `make sdcard`, con la Wi-Fi y el usuario y la contraseña de la
página en su `settings.txt`. Cuando se abra la página, recupera la copia. El kernel y el firmware no están.

Los tamaños cuentan de 1024 en 1024, en KiB y MiB. Un gestor de archivos que cuente de 1000 en 1000
muestra un número mayor para el mismo archivo: 71,0 MB son 67,7 MiB.

La página forma parte del kernel, y no usa HTTPS. En su lugar, la contraseña no viaja nunca por la
red: el navegador solo demuestra que la sabe. Después cada extremo obtiene las mismas claves, a partir de
la contraseña y de un intercambio que quien escuche no puede seguir (X25519), y todo lo que se piden y se
responden va cifrado y firmado con ellas. Lo que alguien haya grabado no sirve para probar contraseñas,
ni se puede leer si más adelante se sabe la contraseña. Tras 5 contraseñas erróneas desde la misma dirección, tiene
que esperar 30 segundos, y una sesión termina tras 10 minutos sin usarse. Aun así:

- Sin HTTPS, el navegador no puede saber si alguien de la red ha cambiado la página antes de llegar, o
  responde en lugar de la placa. Entonces podría conseguir la contraseña, o probar muchas: elige una larga.
  Úsala solo en una red de confianza, y no abras el puerto a internet.
- Quien tenga la tarjeta puede leer la contraseña, como la de la Wi-Fi.
