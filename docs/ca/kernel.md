# El kernel per dins

[ZeroOS](../../README.ca.md) · [English](../en/kernel.md) · **Català** · [Español](../es/kernel.md)

El kernel arrenca directament sobre el maquinari, sense cap altre sistema a sota, i no fa servir cap crate extern.

## Fitxers del codi

**Arrencada**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/boot.s`       | Entrada de tots els nuclis, EL2→EL1, pila, .bss, vectors      |
| `src/main.rs`      | `kernel_main`, les tasques, excepcions i panics               |
| `src/smp.rs`       | Arrencada i aturada dels nuclis 1-3                           |
| `linker.ld`        | Mapa de memòria (kernel a 0x80000)                            |

**Memòria i tasques**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/mmu.rs`       | Taules de pàgines, permisos i caches                          |
| `src/heap.rs`      | Memòria dinàmica                                              |
| `src/sched.rs`     | Planificador de tasques                                       |
| `src/lock.rs`      | Exclusió mútua entre nuclis i entre tasques                   |
| `src/irq.rs`       | Controladors d'interrupcions i despatx                        |
| `src/timer.rs`     | Interrupció periòdica, esperes i temps d'engegada             |

**Programes**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/process.rs`   | Execució de programes i crides al kernel                      |
| `src/programs.rs`  | Engegar i aturar els programes                                |
| `src/origins.rs`   | On eren abans els programes, per tornar-los-hi                |
| `src/space.rs`     | Memòria que veu cada programa                                 |
| `src/elf.rs`       | Lectura d'executables ELF                                     |
| `src/data.rs`      | El que poden fer els programes amb la targeta                 |
| `programs/`        | La biblioteca dels programes                                  |
| `examples/`        | Programes d'exemple                                           |
| `tests/`           | Proves del kernel: "make test"                                |

**Targeta microSD**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/sd.rs`        | Lectura i escriptura de blocs de la microSD                   |
| `src/sdhost.rs`    | Controlador de la microSD                                     |
| `src/fat.rs`       | Lectura i substitució de fitxers en FAT32                     |
| `src/fat/write.rs` | Crear fitxers FAT32, canviar-ne la mida i esborrar-los        |
| `src/fat/edit.rs`  | Fitxers FAT32 que es canvien a trossos, entre diversos        |
| `src/file.rs`      | Fitxers per a les bases de dades, amb el motor dels programes |

**Xarxa**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/chip.rs`      | Identificació i arrencada del xip Wi-Fi                       |
| `src/emmc.rs`      | Controlador del xip Wi-Fi                                     |
| `src/sdio.rs`      | Comunicació amb dispositius SDIO                              |
| `src/wifi.rs`      | Ordres al firmware del xip Wi-Fi                              |
| `src/scan.rs`      | Lectura de les xarxes Wi-Fi trobades                          |
| `src/wpa.rs`       | Negociació de claus amb la xarxa Wi-Fi (WPA2)                 |
| `src/link.rs`      | Estat de la connexió Wi-Fi i cerques de xarxes                |
| `src/cable.rs`     | Cable de xarxa de l'emulador, per a les proves                |
| `src/net.rs`       | Xarxa: ARP, IPv4 i resposta als pings                         |
| `src/dhcp.rs`      | Petició i renovació de l'adreça IP                            |
| `src/mdns.rs`      | Nom de la placa a la xarxa local, `zeroos.local`              |
| `src/dns.rs`       | Cerca de l'adreça d'un nom d'internet                         |
| `src/probe.rs`     | Pings a altres, i qui hi ha a la xarxa local                  |
| `src/services.rs`  | El que ofereixen els aparells de la xarxa                     |
| `src/tcp.rs`       | Connexions TCP                                                |
| `src/socket.rs`    | Connexions de xarxa dels programes                            |
| `src/wake.rs`      | Engegar els ordinadors de la xarxa local                      |
| `src/crypto.rs`    | SHA-1, SHA-256, HMAC, PBKDF2 i AES                            |
| `src/random.rs`    | Generador de números a l'atzar del xip                        |

**Configuració i hora**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/settings.rs`  | Lectura de `settings.txt`                                     |
| `src/settings/`    | Les línies de `settings.txt`, també per a l'ordinador         |
| `src/clock.rs`     | Data i hora                                                   |
| `src/ntp.rs`       | Petició de l'hora a un servidor d'internet                    |
| `src/zone.rs`      | Zones horàries i horari d'estiu                               |
| `src/cron.rs`      | El que es fa a certes hores                                   |
| `src/cron/`        | Quan toca, com a `crontab.txt`                                |
| `src/timezones.txt` | Regles de les zones horàries                                  |

**Administració**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/admin.rs`     | Port per administrar la placa: la pàgina i l'ordinador        |
| `src/admin/`       | El que poden demanar la pàgina i l'ordinador, i els fitxers   |
| `src/admin/app/`   | Codi de la pàgina, un fitxer per a cada secció                |
| `src/update.rs`    | Signatura i xifratge de les actualitzacions                   |
| `src/trial.rs`     | Prova d'un altre kernel o d'una altra configuració            |
| `tools/zboard.rs`  | Ordinador: actualitzacions, configuració, programes, registre |
| `tools/authorities.rs` | Fa la llista d'autoritats en què confien els programes     |
| `tools/template/`  | Fitxers d'un programa nou, per a `zboard new`                 |

**Missatges i errors**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/console.rs`   | Missatges amb el seu nivell, a la pantalla, la UART i el registre |
| `src/log.rs`       | Registre a la microSD, en diversos fitxers                    |
| `src/screen.rs`    | Pantalla de text per HDMI                                     |
| `src/uart.rs`      | Port sèrie PL011                                              |
| `src/fatal.rs`     | Desar els errors que aturen el kernel, i reiniciar            |
| `src/hang.rs`      | Adonar-se que el kernel s'ha penjat                           |
| `src/restart.rs`   | Reinici de la placa i el seu watchdog                         |

**Pins i xip**

| Fitxer             | Què fa                                                        |
| ------------------ | ------------------------------------------------------------- |
| `src/gpio.rs`      | Pins i LED                                                    |
| `src/pins.rs`      | Pins del connector per als programes                          |
| `src/i2c.rs`       | Aparells I2C per als programes                                |
| `src/spi.rs`       | Aparells SPI per als programes                                |
| `src/pwm.rs`       | Pins que pugen i baixen sols (PWM)                            |
| `src/mailbox.rs`   | Peticions al firmware de la GPU                               |
| `src/mmio.rs`      | Accés als registres del xip                                   |
| `sd/config.txt`    | Configuració del firmware                                     |

La MMU fa un mapa d'identitat: codi només executable, constants només de lectura i
dades no executables. L'adreça 0 i la pàgina de sota la pila no estan mapejades,
de manera que els punters nuls i els desbordaments de pila donen una excepció.

Un error fatal del kernel en qualsevol nucli atura els altres i, al cap de 10 segons,
reinicia la placa (vegeu [Registre](log.md)). Un error d'un programa només atura el
programa.

## Tasques

    let nom = String::from("món");
    let creada = sched::spawn("salutacio", move || {
        for _ in 0..3 {
            println!("hola, {nom}");
            sched::sleep_ms(100);
        }
    });

Una tasca acaba quan la funció retorna, i llavors se n'allibera la memòria. No hi ha
cap límit fix: cadascuna gasta 64 KiB de pila, i `spawn` retorna `false` si no n'hi ha
prou. Es reparteixen entre els quatre nuclis, i el timer els treu el torn cada 10 ms
si no el cedeixen abans amb `sched::sleep_ms` o `sched::yield_now`.

Com que una tasca es pot interrompre i continuar en un altre nucli en qualsevol
moment, les dades compartides s'han de protegir:

- Amb atòmics o `Lock`, si l'operació és curta. Dins de `Lock::with` no es pot dormir
  ni cedir el torn.
- Amb `Mutex`, si és llarga. Qui espera dorm, i només serveix des de tasques.

## Memòria dinàmica

`Box`, `Vec`, `String`, `format!` i la resta del crate `alloc` funcionen des de
qualsevol tasca i nucli:

    use alloc::{format, vec::Vec};

Fa servir tota la RAM lliure a partir dels 2 MiB. Cada petició ocupa una potència de
dos, de 32 bytes a 128 MiB: demanar 5 KiB en gasta 8. Si no hi ha prou memòria, el
kernel s'atura amb un error; per evitar-ho hi ha `Vec::try_reserve`.

La memòria que es comparteixi amb la GPU o el DMA (que no veuen les caches de
l'ARM) s'haurà de netejar o invalidar explícitament.

## Fitxers de la microSD

    for entrada in fat::list("/")? {
        println!("{} ({} bytes)", entrada.name, entrada.size);
    }
    let dades: Vec<u8> = fat::read("/carpeta/fitxer.txt")?;

Fa servir la primera partició FAT32, admet noms llargs i no distingeix majúscules de
minúscules. Cal cridar abans `fat::mount`, i tot plegat només funciona des de tasques.
`read` carrega el fitxer sencer a la memòria; per llegir-lo a trossos hi ha `fat::open`.

Hi ha diverses maneres d'escriure. `fat::replace` substitueix el contingut d'un fitxer per
un altre d'exactament la mateixa mida, sense tocar l'estructura del sistema de fitxers.
`fat::write` crea un fitxer, o el substitueix per un altre de qualsevol mida: el contingut
nou s'escriu en espai lliure i només després ocupa el lloc de l'antic, de manera que, si es
talla el corrent, sempre hi ha un fitxer sencer, l'antic o el nou. `fat::append` allarga un
fitxer, `fat::remove` l'esborra i `fat::create_directory` crea una carpeta. Totes comproven el
que escriuen. Un fitxer obert ja no es pot llegir quan se substitueix o s'esborra.

Els programes només poden escriure a la seva carpeta, dins de `data`, i no ho poden llegir tot:
com que poden fer servir la xarxa, el kernel no els deixa obrir el que han desat els altres
programes, ni res que pugui revelar la contrasenya de la Wi-Fi o la clau de les actualitzacions.
És a dir, la carpeta `system`, els fitxers i les carpetes que comencen amb un
punt (com la paperera que alguns ordinadors deixen a la targeta) i els fitxers que es diuen
`settings.txt` o `wifi.txt`, a qualsevol carpeta. Si deses a la targeta una còpia de la
configuració amb un altre nom, els programes la podran llegir.
