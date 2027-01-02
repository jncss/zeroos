# Programas propios

[ZeroOS](../../README.es.md) · [English](../en/projects.md) · [Català](../ca/projects.md) · **Español**

Para hacer programas no hace falta el proyecto de ZeroOS: cada uno puede estar en una carpeta propia, y
compilarse, enviarse y arrancarse en la placa desde VSCode. La placa ya tiene que estar en la red, con una
`update.key` en la configuración: véase [Desde el ordenador](computer.md#actualizar).

Esto es para los programas en Rust. Para los que son en Go, véase
[la misma guía en zeroos-go](https://github.com/jncss/zeroos-go/blob/main/docs/es/projects.md).

## Una sola vez en cada ordenador

1. Instala [Rust](https://rustup.rs) y, en VSCode, la extensión rust-analyzer.
2. Instala el programa que habla con las placas:

       cargo install --git https://github.com/jncss/zeroos zboard

   El mismo comando, más adelante, lo actualiza.
3. Copia la clave de la placa, el archivo `update.key` que `make key` creó en el proyecto de ZeroOS:

       mkdir -p ~/.config/zeroos
       cp update.key ~/.config/zeroos/

## Para cada programa

    zboard new luz
    code luz

El programa está en `src/main.rs`, y empieza siendo el más pequeño. **Ctrl+Mayús+B** lo compila, lo
envía a `zeroos.local`, lo arranca allí, deteniendo el anterior si estaba en marcha, y muestra los
mensajes de la placa. Sin VSCode, `zboard install --watch` hace lo mismo, desde la carpeta del programa.

En "Terminal > Run Task..." están las otras tareas: arrancarlo en otra placa, solo compilarlo, y ver
cómo están los programas de la placa.

Lo que pueden hacer los programas está en [Programas](programs.md). El programa se queda en la tarjeta.
Para elegir si se arranca con la placa, usa "Programs", en la
[página de administración](administration.md), o `programs.startup` en la [configuración](settings.md):
sin esa línea, se arrancan todos.

Un programa [en Lua](programs.md#en-lua) no necesita ninguna carpeta ni compilar nada: `zboard install --watch lamp.lua`
envía el archivo y lo ejecuta. El [intérprete](https://github.com/jncss/zeroos-lua/blob/main/README.es.md) tiene que estar en la placa. Si tiene varios archivos, ponlos en una carpeta con
un `main.lua`, y envíala entera: `zboard install --watch garden`.

## Varias placas

Ponle un nombre propio a cada una, con `net.hostname` en la configuración. Cada programa recuerda en
`boards.txt` cuáles son sus placas, una en cada línea, y se envía a todas:

    zboard new luz --board cocina.local --board garaje.local

Para enviarlo a otras solo una vez:

    zboard install --board desvan.local

Si una falla, el programa va igualmente a las demás. Cuando hay varias, cada mensaje lleva delante el
nombre de su placa.

La clave `~/.config/zeroos/update.key` es para todas las placas. Si una tiene otra clave, guárdala con el
nombre de la placa, tal como está en `boards.txt` pero sin el puerto: `~/.config/zeroos/cocina.local.key`.
Con la misma clave en todas, quien coja una de las tarjetas puede controlar las demás: para una placa al
alcance de otras personas, es mejor una clave propia.

## Otras órdenes

En la carpeta de un programa, van a sus placas. En cualquier otro lugar, a `zeroos.local`. Para otras,
añade `--board`.

| Orden                                   | Qué hace                                           |
| --------------------------------------- | -------------------------------------------------- |
| `zboard programs`                       | Muestra cómo están los programas de la placa       |
| `zboard programs stop luz`              | Lo detiene; también `start` y `restart`            |
| `zboard programs remove luz`            | Lo borra de la tarjeta                             |
| `zboard watch`                          | Muestra los mensajes, hasta Ctrl+C                 |
| `zboard files archivos`                 | Lista lo que han guardado los programas            |
| `zboard files archivos get luz`         | Baja lo que ha guardado a la carpeta `archivos`    |
| `zboard logs registros`                 | Baja el registro a la carpeta `registros`          |
| `zboard restart`                        | Reinicia la placa                                  |

## Versiones

`Cargo.lock` guarda la versión de la biblioteca con la que se ha hecho un programa. `cargo update` toma la
más nueva. Si es más nueva que el kernel de la placa, puede que el programa no se arranque, y la placa
dice `it was built for a newer ZeroOS: update the kernel`.
