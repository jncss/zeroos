# zeroos

Arrencada baremetal en Rust per a la Raspberry Pi Zero 2 W (AArch64, sense
dependències). Inicialitza la CPU, activa la MMU i les caches,
engega els quatre nuclis, hi reparteix tasques, gestiona la memòria dinàmica,
llegeix fitxers de la microSD, n'executa programes en mode usuari i escriu per la
pantalla HDMI i per la UART.

## Ús

    make          # genera build/kernel8.img i els programes de build/programs
    make qemu     # l'executa a QEMU (per sortir: Ctrl-A i després X al terminal)
    make sdcard   # prepara build/sdcard, baixant-hi el firmware
    make objdump  # desassembla el kernel

Cal `rustup`; el target i les eines LLVM s'instal·len sols. `make qemu` també crea
una microSD de prova, `build/sd.img`, i per això necessita `sfdisk`, `mkfs.fat`
(paquet dosfstools) i `mcopy` (paquet mtools).

## A la placa

1. Formata la primera partició d'una microSD (taula MBR) en FAT32.
2. Copia-hi el **contingut** de `build/sdcard/`, a l'arrel, amb la carpeta `programs`.
3. Connecta el monitor al port mini-HDMI i alimenta la placa.

Ha de sortir el text a la pantalla, amb la llista de fitxers de la microSD, i el LED
verd ha de fer un cicle per segon. Si
el LED parpelleja però no surt res, el problema és a la pantalla; si no parpelleja,
el kernel no ha arrencat.

### Consola sèrie (opcional)

El mateix text surt per la UART a 115200 baud. Cal un adaptador USB-sèrie **de
3,3 V** (5 V poden fer malbé la placa):

| Adaptador | Raspberry Pi      |
|-----------|-------------------|
| GND       | pin 6 (GND)       |
| RX        | pin 8 (GPIO 14)   |
| TX        | pin 10 (GPIO 15)  |

Per obrir-la, per exemple: `picocom -b 115200 /dev/ttyUSB0`.

## Estructura

| Fitxer          | Què fa                                                      |
|-----------------|-------------------------------------------------------------|
| `src/boot.s`    | Entrada de tots els nuclis, EL2→EL1, pila, .bss, vectors    |
| `src/main.rs`   | `kernel_main`, les tasques, excepcions i panics             |
| `src/smp.rs`    | Arrencada i aturada dels nuclis 1-3                         |
| `src/heap.rs`   | Memòria dinàmica                                            |
| `src/sched.rs`  | Planificador de tasques                                     |
| `src/lock.rs`   | Exclusió mútua entre nuclis i entre tasques                 |
| `src/sd.rs`     | Lectura de blocs de la microSD                              |
| `src/fat.rs`    | Lectura de fitxers i carpetes en FAT32                      |
| `src/process.rs`| Execució de programes i crides al kernel                    |
| `src/space.rs`  | Memòria que veu cada programa                               |
| `src/elf.rs`    | Lectura d'executables ELF                                   |
| `programs/`     | Els programes i la seva biblioteca                          |
| `src/console.rs`| `println!`, cap a la pantalla i la UART                     |
| `src/screen.rs` | Pantalla de text per HDMI                                   |
| `src/mailbox.rs`| Peticions al firmware de la GPU                             |
| `src/uart.rs`   | Port sèrie PL011                                            |
| `src/gpio.rs`   | Pins i LED                                                  |
| `src/mmu.rs`    | Taules de pàgines, permisos i caches                        |
| `src/irq.rs`    | Controladors d'interrupcions i despatx                      |
| `src/timer.rs`  | Interrupció periòdica, esperes i temps d'engegada           |
| `linker.ld`     | Mapa de memòria (kernel a 0x80000)                          |
| `sd/config.txt` | Configuració del firmware                                   |

La MMU fa un mapa d'identitat: codi només executable, constants només de lectura i
dades no executables. L'adreça 0 i la pàgina de sota la pila no estan mapejades,
de manera que els punters nuls i els desbordaments de pila donen una excepció.

Un error fatal del kernel en qualsevol nucli atura els altres. Un error d'un programa
només atura el programa.

## Tasques

    let nom = String::from("món");
    let creada = sched::spawn("salutacio", move || {
        for _ in 0..3 {
            println!("hola, {nom}");
            sched::sleep_ms(100);
        }
    });

Una tasca acaba quan la funció retorna, i llavors se n'allibera la memòria. No hi ha
cap límit fix: cadascuna gasta 16 KB de pila, i `spawn` retorna `false` si no n'hi ha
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

Fa servir tota la RAM lliure a partir dels 2 MB. Cada petició ocupa una potència de
dos, de 32 bytes a 128 MB: demanar 5 KB en gasta 8. Si no hi ha prou memòria, el
kernel s'atura amb un error; per evitar-ho hi ha `Vec::try_reserve`.

La memòria que es comparteixi amb la GPU o el DMA (que no veuen les caches de
l'ARM) s'haurà de netejar o invalidar explícitament.

## Programes

En arrencar, el kernel executa alhora tots els fitxers `.elf` de la carpeta `programs`
de la microSD. S'executen en mode usuari (EL0): cadascun només veu la seva memòria, i
el kernel l'atura si prova de fer res més. N'hi ha tres d'exemple:

- `hola` escriu i dorm.
- `primers` calcula sense parar, per comprovar que no bloqueja els altres.
- `intrus` prova de llegir la memòria del kernel, que l'ha d'aturar.

Per fer-ne un de nou, crea `programs/src/bin/nom.rs`:

    #![no_std]
    #![no_main]

    use programs::{println, sleep_ms};

    programs::program!(main);

    fn main() {
        println!("bon dia");
        sleep_ms(1000);
    }

`make sdcard` el compila i el deixa a `build/sdcard/programs`. Perquè l'editor no hi
marqui errors falsos, afegeix-lo també a `programs/Cargo.toml`, com els altres.

Les crides al kernel són a `programs/src/abi.rs`: escriure, dormir, saber l'hora i
acabar. De moment, un programa no pot llegir fitxers, demanar més memòria ni fer servir
els registres de coma flotant (`f32` i `f64` funcionen, però calculats per programa).
Té 64 KB de pila, i n'hi pot haver 255 alhora.

## Fitxers de la microSD

    for entrada in fat::list("/")? {
        println!("{} ({} bytes)", entrada.name, entrada.size);
    }
    let dades: Vec<u8> = fat::read("/carpeta/fitxer.txt")?;

Només es pot llegir: el kernel no té cap ordre d'escriptura, de manera que no pot
fer malbé el contingut de la targeta. Fa servir la primera partició FAT32, admet noms
llargs i no distingeix majúscules de minúscules. Cal cridar abans `fat::mount`, i
tot plegat només funciona des de tasques. `read` carrega el fitxer sencer a la memòria.

La font de la pantalla és [Spleen](https://github.com/fcambus/spleen) 8x16 2.3.0,
de Frederic Cambus, amb llicència BSD de 2 clàusules (vegeu `font/LICENSE`).
