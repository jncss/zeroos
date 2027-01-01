# Tareas programadas

[ZeroOS](../../README.es.md) · [English](../en/schedule.md) · [Català](../ca/schedule.md) · **Español**

La placa puede poner en marcha y detener programas, encender ordenadores, o reiniciarse, a ciertas horas. En "Schedule", en la
[página de administración](administration.md), pulsa "Add job" y elige cuándo y qué: cada tantos
minutos u horas, cada día, algunos días de la semana o una vez al mes. Antes de guardarlo se ven las
próximas veces. Cada tarea se puede apagar sin quitarla, o hacer al instante para probarla, y la tabla
dice cómo fue la última vez.

Las tareas están en `crontab.txt`, en la raíz de la tarjeta, con el formato del cron de Linux. En "Text" se
puede editar todo el archivo:

    # minute hour day month weekday  what
    0 8 * * 1-5       start lights on
    0 23 * * *        stop lights
    */15 9-17 * * *   start storage
    0 8 * * 1-5       wake Oficina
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
| `wake <ordenador>`                | Enciende un ordenador de la red local                 |
| `reboot`                          | Reinicia la placa, si lleva 5 minutos encendida       |

Es lo mismo que hacerlo en "Programs": un programa que falla se vuelve a arrancar, sin esperar a la vez
siguiente. Los argumentos son un texto que el programa recibe con `process::arguments()`.

Los ordenadores son los de "Wake", en "Network", en la [página de administración](administration.md): la tarea lleva el nombre que tienen ahí, y
cambia con él. La placa no sabe si el ordenador se ha encendido.

Las horas son las de la [zona horaria](network.md) de la placa. Cuando se adelanta el reloj, una tarea de
una hora que ese día no existe se hace justo después del cambio; cuando se atrasa, no se hace dos veces. La
placa tiene que saber la hora: hasta que la red no se la dice no hace nada, y lo que se tenía que hacer
mientras estaba apagada no se hace más tarde. Cada tarea hecha deja una línea en el [registro](log.md).
Puede haber hasta 100 tareas.
