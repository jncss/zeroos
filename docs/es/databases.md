# Bases de datos

[ZeroOS](../../README.es.md) · [English](../en/databases.md) · [Català](../ca/databases.md) · **Español**

Para datos que crecen, o que hay que buscar, un programa puede tener una base de datos en un archivo. Es una parte de la
biblioteca, y no hay que instalar ni arrancar nada. Cada tabla tiene los registros de un struct:

    use programs::{db::{Database, Error}, record, time::Time};

    record! {
        #[derive(Clone, Debug)]
        pub struct Client in "clients" {
            pub id: i64 => key serial,
            pub name: String => index(text),
            pub city: Option<String> => index,
            pub email: String => unique,
            pub since: Time,
        }
    }

    let mut db = Database::open("shop.db")?;    // o la crea
    db.prepare::<Client>()?;                    // hace la tabla, o la adapta

En la carpeta del programa, la base de datos es solo para él. En `/shared`, como `/shared/shop.db`, varios programas
pueden usar la misma a la vez: mientras uno cambia algo, los demás esperan, 10 segundos como mucho.

## Los campos

Pueden ser números enteros, `f32`, `f64`, `bool`, `String`, `Vec<u8>` y `Time`. Con `Option`, también pueden no tener
nada. Después del `=>`, cada uno puede tener unas marcas:

| Marca                              | Qué hace                                                                         |
|------------------------------------|----------------------------------------------------------------------------------|
| `key`                              | La clave, distinta en cada registro. Si la tienen varios campos, la forman entre todos |
| `serial`                           | Si es 0 al guardarlo, recibe el número siguiente                                 |
| `index`                            | Los registros se pueden buscar, y ordenar, por este campo                        |
| `unique`                           | Lo mismo, y dos registros no pueden tener el mismo valor                         |
| `references("clients")`            | Es la clave de un registro de esa tabla, que no se puede borrar mientras esté este. También necesita `index` |
| `references("clients", cascade)`   | Lo mismo, pero este se borra con el otro                                         |
| `was("phone")`                     | El nombre que tenía antes el campo, para que conserve lo que tiene               |

Con `index(text)` no importan las mayúsculas ni los acentos; con `index(descending)`, los mayores van primero. Un índice
de varios campos tiene un nombre, el mismo en todos, como `index("city_name")`. Un número, como en
`index("city_name", 2)`, los pone en un orden distinto del del struct.

Cuando el struct cambia, `prepare` adapta la tabla: añade los campos y los índices que faltan, y quita los índices que ya
no están. Los campos nuevos tienen 0, o nada, en los registros que ya había. Los campos que ya no están en el struct se
conservan. La clave y los tipos de los campos no pueden cambiar.

## Guardar y buscar registros

    db.insert(&mut anna)?;                      // si su id era 0, ahora tiene su número
    let client: Option<Client> = db.get(7)?;
    db.update(&anna)?;                          // tiene que estar
    db.save(&mut anna)?;                        // tanto si está como si no
    db.remove::<Client>(7)?;                    // false si no estaba

Para buscar varios, `find` usa un índice, o la clave si no hay `by`. Los registros salen en su orden:

    let list = db.find::<Client>().by("city").equal("Girona").list()?;
    let count = db.find::<Client>().by("name").starts_with("an").count()?;
    let last = db.find::<Client>().reverse().first()?;
    db.find::<Client>().by("city").from("A").before("M").each(|client| println!("{client:?}"))?;
    let page = db.find::<Client>().by("name").after_record(&anna).limit(20).list()?;
    db.find::<Client>().filter(|client| client.email.is_empty()).remove()?;
    db.find::<Client>().by("city").equal("Vic").update(|client| client.city = None)?;

`equal`, `from`, `after`, `to` y `before` pueden tener varios valores, para las claves y los índices de varios campos:
`equal(("Girona", "Anna"))`, o solo los primeros. `filter` sirve para cualquier campo, pero lee todos los demás
registros: en tablas grandes, usa primero un índice.

## Todo o nada

Por sí solo, cada cambio se guarda en la tarjeta antes de volver. Con `change`, se guardan varios de golpe:

    db.change(|changes| {
        changes.insert(&mut anna)?;
        changes.insert(&mut invoice)?;
        Ok(())
    })?;

Si se va la luz, o la función devuelve un error, no está ninguno: `Error::Cancelled` sirve para eso. También es mucho más
rápido que guardarlos de uno en uno. Del mismo modo, `read` deja leer varias cosas sin que nadie pueda cambiarlas
mientras tanto.

## Límites

Una clave puede tener 1024 bytes, y un registro, 16 MiB. El archivo puede tener hasta 4 GiB, y no se hace más pequeño
cuando se borran registros: su sitio se vuelve a usar. Un programa con una base de datos ocupa unos 300 KiB más.

## En el navegador

La [página de administración](administration.md) abre cualquier base de datos de la tarjeta: en "Files", pulsa su nombre para
ver sus registros, buscarlos y cambiarlos, y para cambiar sus tablas. "New database" crea una. Los programas buscan las tablas y
los campos por su nombre: si allí se borra uno o se le cambia el nombre, `prepare` lo vuelve a crear, vacío.

## En el ordenador

Los archivos son los de [goisam](https://github.com/jncss/goisam), una base de datos para programas en Go. Su herramienta
los enseña, los comprueba, y puede recuperar lo que queda en uno dañado:

    make files GET=database/clients.db
    goisam show build/files/database/clients.db

Los programas en Go para la placa, hechos con [zeroos-go](https://github.com/jncss/zeroos-go/blob/main/README.es.md), también pueden
usar goisam, y compartir un archivo de `/shared` con los de Rust.

El ejemplo `database` guarda unos cuantos clientes, y mide cuánto tarda.
