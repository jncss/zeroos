//! Crides al kernel. Aquest fitxer el fan servir tant el kernel com els programes.
//!
//! Es fan amb `svc #0`: el número de crida va a x8 i els arguments, a partir de x0. El
//! resultat torna a x0, i la resta de registres no canvien. Si la crida falla, el
//! resultat és un `Error`.
//!
//! Els textos són UTF-8 i es passen amb dos arguments: adreça i mida. Els camins
//! comencen a l'arrel de la microSD i se separen amb `/`.
//!
//! Els fitxers, les carpetes i els programes que se n'engeguen s'identifiquen amb un
//! número que dona el kernel, i que val fins que es fa `CLOSE` o s'acaba el programa.

/// Acaba el programa. x0: codi de sortida, 0 si tot ha anat bé.
pub const EXIT: usize = 0;
/// Escriu un text a la consola. x0, x1: text. Retorna els bytes escrits, que no són mai
/// més de `MAX_WRITE`.
pub const WRITE: usize = 1;
/// Adorm el programa. x0: mil·lisegons.
pub const SLEEP_MS: usize = 2;
/// Retorna els mil·lisegons que fa que la placa està engegada.
pub const UPTIME_MS: usize = 3;
/// Copia el text amb què s'ha engegat el programa. x0, x1: on, i quant hi cap. Retorna
/// la mida total del text, encara que no hi càpiga sencer.
pub const ARGUMENTS: usize = 4;

/// Demana memòria. x0: bytes. Retorna l'adreça, múltiple de 64 KB, d'una zona plena de
/// zeros i arrodonida a pàgines de 4 KB.
pub const ALLOCATE: usize = 5;
/// Torna una zona de memòria sencera. x0: l'adreça que havia donat `ALLOCATE`.
pub const FREE: usize = 6;

/// Obre un fitxer. x0, x1: camí. Retorna el número.
pub const OPEN_FILE: usize = 7;
/// Obre una carpeta. x0, x1: camí. Retorna el número. El contingut es llegeix com si fos
/// un fitxer, amb una entrada darrere l'altra. Cadascuna té: mida (8 bytes), 1 si és una
/// carpeta o 0 si no (1 byte), mida del nom (2 bytes) i nom. Els números són
/// little-endian.
pub const OPEN_DIRECTORY: usize = 8;
/// Retorna la mida del contingut. x0: número de fitxer o carpeta.
pub const SIZE: usize = 9;
/// Llegeix un tros. x0: número de fitxer o carpeta; x1: posició on comença; x2, x3: on
/// es copia, i quants bytes. Retorna els bytes llegits, que no són mai més de
/// `MAX_READ`. 0 vol dir que ja no n'hi ha més.
pub const READ: usize = 10;

/// Engega un altre programa. x0, x1: camí; x2, x3: text que rebrà amb `ARGUMENTS`.
/// Retorna el número, sense esperar que acabi.
pub const START: usize = 11;
/// Espera que acabi un programa. x0: número. Retorna el codi de sortida, de 32 bits, o
/// `FAULTED` si l'ha aturat el kernel.
pub const WAIT: usize = 12;
/// Oblida un número. x0: número. Si és d'un programa, no l'atura.
pub const CLOSE: usize = 13;

/// El que s'escriu en una sola crida surt seguit, sense barrejar-se amb res més.
pub const MAX_WRITE: usize = 256;
pub const MAX_READ: usize = 32 << 10;
/// Mida màxima dels camins i dels arguments.
pub const MAX_TEXT: usize = 1024;
/// Números que pot tenir ocupats alhora un programa.
pub const MAX_HANDLES: usize = 16;

pub const FAULTED: usize = 1 << 32;

/// Per què ha fallat una crida. El primer es representa amb `usize::MAX`, el segon amb
/// `usize::MAX - 1`, i així successivament.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    /// La crida no existeix o algun argument és incorrecte.
    Invalid,
    NotFound,
    NotAFile,
    NotADirectory,
    /// La microSD no es pot llegir, o té el sistema de fitxers malmès.
    Card,
    NoMemory,
    NotExecutable,
    /// Hi ha massa programes en marxa, o massa números ocupats.
    TooMany,
}

// Cada banda només en fa servir una part.
#[allow(dead_code)]
impl Error {
    const ALL: [Self; 8] = [
        Self::Invalid,
        Self::NotFound,
        Self::NotAFile,
        Self::NotADirectory,
        Self::Card,
        Self::NoMemory,
        Self::NotExecutable,
        Self::TooMany,
    ];

    /// El valor de x0 que correspon a un resultat.
    pub fn encode(result: Result<usize, Self>) -> usize {
        result.unwrap_or_else(|error| usize::MAX - error as usize)
    }

    /// Desfà `encode`.
    pub fn decode(value: usize) -> Result<usize, Self> {
        match Self::ALL.get(usize::MAX - value) {
            Some(&error) => Err(error),
            None => Ok(value),
        }
    }
}
