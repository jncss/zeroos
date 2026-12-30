//! Crides al kernel. Aquest fitxer el fan servir tant el kernel com els programes.
//!
//! Es fan amb `svc #0`: el número de crida va a x8 i els arguments a x0 i x1. El
//! resultat torna a x0, i la resta de registres no canvien.

/// Acaba el programa. x0: codi de sortida, 0 si tot ha anat bé.
pub const EXIT: usize = 0;
/// Escriu text UTF-8 a la consola. x0: adreça; x1: mida. Retorna els bytes escrits,
/// que no són mai més de `MAX_WRITE`.
pub const WRITE: usize = 1;
/// Adorm el programa. x0: mil·lisegons.
pub const SLEEP_MS: usize = 2;
/// Retorna els mil·lisegons que fa que la placa està engegada.
pub const UPTIME_MS: usize = 3;

/// Resultat d'una crida que no existeix o amb arguments incorrectes.
pub const ERROR: usize = usize::MAX;

/// El que s'escriu en una sola crida surt seguit, sense barrejar-se amb res més.
pub const MAX_WRITE: usize = 256;
