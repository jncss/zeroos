# Bases de dades

[ZeroOS](../../README.ca.md) · [English](../en/databases.md) · **Català** · [Español](../es/databases.md)

Per a dades que creixen, o que s'han de buscar, un programa pot tenir una base de dades en un fitxer. És una part de la
biblioteca, i no cal instal·lar ni engegar res. Cada taula té els registres d'un struct:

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
    db.prepare::<Client>()?;                    // fa la taula, o l'adapta

A la carpeta del programa, la base de dades és només per a ell. A `/shared`, com ara `/shared/shop.db`, diversos
programes poden fer servir la mateixa alhora: mentre un hi canvia alguna cosa, els altres s'esperen, 10 segons com a molt.

## Els camps

Poden ser nombres enters, `f32`, `f64`, `bool`, `String`, `Vec<u8>` i `Time`. Amb `Option`, també poden no tenir res.
Després del `=>`, cadascun pot tenir unes marques:

| Marca                              | Què fa                                                                           |
|------------------------------------|----------------------------------------------------------------------------------|
| `key`                              | La clau, diferent a cada registre. Si la tenen diversos camps, la fan entre tots |
| `serial`                           | Si és 0 en desar-lo, rep el número següent                                       |
| `index`                            | Els registres es poden buscar, i ordenar, per aquest camp                        |
| `unique`                           | El mateix, i dos registres no poden tenir el mateix valor                        |
| `references("clients")`            | És la clau d'un registre d'aquella taula, que no es pot esborrar mentre hi hagi aquest. També necessita `index` |
| `references("clients", cascade)`   | El mateix, però aquest s'esborra amb l'altre                                     |
| `was("phone")`                     | El nom que tenia abans el camp, perquè conservi el que té                        |

Amb `index(text)` no importen les majúscules ni els accents; amb `index(descending)`, els més grans van primer. Un índex
de diversos camps té un nom, el mateix a tots, com ara `index("city_name")`. Un número, com a `index("city_name", 2)`,
els posa en un ordre diferent del de l'struct.

Quan l'struct canvia, `prepare` adapta la taula: hi afegeix els camps i els índexs que falten, i en treu els índexs que ja
no hi són. Els camps nous tenen 0, o res, en els registres que ja hi havia. Els camps que ja no són a l'struct es
conserven. La clau i els tipus dels camps no poden canviar.

## Desar i buscar registres

    db.insert(&mut anna)?;                      // si el seu id era 0, ara té el seu número
    let client: Option<Client> = db.get(7)?;
    db.update(&anna)?;                          // hi ha de ser
    db.save(&mut anna)?;                        // tant si hi és com si no
    db.remove::<Client>(7)?;                    // false si no hi era

Per buscar-ne uns quants, `find` fa servir un índex, o la clau si no hi ha `by`. Els registres surten en el seu ordre:

    let list = db.find::<Client>().by("city").equal("Girona").list()?;
    let count = db.find::<Client>().by("name").starts_with("an").count()?;
    let last = db.find::<Client>().reverse().first()?;
    db.find::<Client>().by("city").from("A").before("M").each(|client| println!("{client:?}"))?;
    let page = db.find::<Client>().by("name").after_record(&anna).limit(20).list()?;
    db.find::<Client>().filter(|client| client.email.is_empty()).remove()?;
    db.find::<Client>().by("city").equal("Vic").update(|client| client.city = None)?;

`equal`, `from`, `after`, `to` i `before` poden tenir diversos valors, per a les claus i els índexs de diversos camps:
`equal(("Girona", "Anna"))`, o només els primers. `filter` serveix per a qualsevol camp, però llegeix tots els altres
registres: en taules grans, fes servir primer un índex.

## Tot o res

Tot sol, cada canvi es desa a la targeta abans de tornar. Amb `change`, se'n desen uns quants de cop:

    db.change(|changes| {
        changes.insert(&mut anna)?;
        changes.insert(&mut invoice)?;
        Ok(())
    })?;

Si se'n va el corrent, o la funció torna un error, no n'hi ha cap: `Error::Cancelled` serveix per a això. També és molt
més ràpid que desar-los d'un en un. De la mateixa manera, `read` deixa llegir diverses coses sense que ningú les pugui
canviar mentrestant.

## Límits

Una clau pot tenir 1024 bytes, i un registre, 16 MiB. El fitxer pot tenir fins a 4 GiB, i no es fa més petit quan
s'esborren registres: el seu lloc es torna a fer servir. Un programa amb una base de dades ocupa uns 300 KiB més.

## Al navegador

La [pàgina d'administració](administration.md) obre qualsevol base de dades de la targeta: a "Files", prem-ne el nom per veure'n
els registres, buscar-los i canviar-los, i per canviar-ne les taules. "New database" en crea una. Els programes busquen les
taules i els camps pel nom: si allà se n'esborra un o se li canvia el nom, `prepare` el torna a crear, buit.

## A l'ordinador

Els fitxers són els de [goisam](https://github.com/jncss/goisam), una base de dades per a programes en Go. La seva eina
els ensenya, els comprova, i pot recuperar el que queda en un de malmès:

    make files GET=database/clients.db
    goisam show build/files/database/clients.db

Els programes en Go per a la placa, fets amb [zeroos-go](https://github.com/jncss/zeroos-go/blob/main/README.ca.md), també poden fer
servir goisam, i compartir un fitxer de `/shared` amb els de Rust.

L'exemple `database` desa uns quants clients, i mesura quant triga.
