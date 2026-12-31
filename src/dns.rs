//! Noms d'internet: pregunta quina adreça té un nom (RFC 1035).

use alloc::vec::Vec;
use core::net::Ipv4Addr;

pub const PORT: u16 = 53;

const HEADER: usize = 12;
const FLAG_RESPONSE: u8 = 1 << 7;
/// Que el servidor busqui la resposta, si no la sap.
const FLAG_RECURSE: u8 = 1 << 0;
const NAME_NOT_FOUND: u8 = 3;
const KIND_ADDRESS: u16 = 1;
const CLASS_INTERNET: u16 = 1;

#[derive(Debug, PartialEq)]
pub enum Error {
    /// El nom no existeix, o no té cap adreça IPv4.
    NotFound,
    /// El servidor no pot respondre, amb aquest codi.
    Refused(u8),
}

/// Pregunta en curs.
pub struct Query {
    name: &'static str,
    id: u16,
}

impl Query {
    /// `id` ha de ser un número a l'atzar: així és més difícil falsificar la resposta.
    pub fn new(name: &'static str, id: u16) -> Self {
        Self { name, id }
    }

    /// Missatge per enviar al servidor.
    pub fn message(&self) -> Vec<u8> {
        let mut message = Vec::new();
        message.extend(self.id.to_be_bytes());
        message.extend([FLAG_RECURSE, 0]);
        message.extend([0, 1, 0, 0, 0, 0, 0, 0]); // una pregunta
        for label in self.name.split('.') {
            message.push(label.len() as u8);
            message.extend(label.as_bytes());
        }
        message.push(0);
        message.extend(KIND_ADDRESS.to_be_bytes());
        message.extend(CLASS_INTERNET.to_be_bytes());
        message
    }

    /// Interpreta una resposta. Retorna `None` si no és d'aquesta pregunta o està malmesa.
    pub fn answer(&self, message: &[u8]) -> Option<Result<Ipv4Addr, Error>> {
        let header = message.first_chunk::<HEADER>()?;
        let question = self.message().split_off(HEADER);
        // El servidor hi repeteix la pregunta. Els noms no distingeixen majúscules.
        let repeated = message.get(HEADER..HEADER + question.len())?;
        let is_answer = header[..2] == self.id.to_be_bytes()
            && header[2] & FLAG_RESPONSE != 0
            && header[4..6] == [0, 1]
            && repeated.eq_ignore_ascii_case(&question);
        if !is_answer {
            return None;
        }
        match header[3] & 0xF {
            0 => {}
            NAME_NOT_FOUND => return Some(Err(Error::NotFound)),
            code => return Some(Err(Error::Refused(code))),
        }

        // Si el nom és un àlies, primer surt l'àlies i després les adreces.
        let mut rest = &message[HEADER + question.len()..];
        for _ in 0..u16::from_be_bytes([header[6], header[7]]) {
            rest = skip_name(rest)?;
            // Tipus, classe, durada i mida.
            let (record, content) = rest.split_first_chunk::<10>()?;
            let size = u16::from_be_bytes([record[8], record[9]]);
            let (content, next) = content.split_at_checked(size.into())?;
            rest = next;
            let is_address = record[..2] == KIND_ADDRESS.to_be_bytes()
                && record[2..4] == CLASS_INTERNET.to_be_bytes();
            if is_address && let Ok(address) = <[u8; 4]>::try_from(content) {
                return Some(Ok(address.into()));
            }
        }
        Some(Err(Error::NotFound))
    }
}

/// Retorna el que hi ha després d'un nom.
fn skip_name(mut data: &[u8]) -> Option<&[u8]> {
    /// Els dos bits alts diuen que la resta del nom és en un altre lloc del missatge.
    const POINTER: u8 = 0b1100_0000;
    loop {
        let (&size, rest) = data.split_first()?;
        match size {
            0 => return Some(rest),
            POINTER.. => return rest.get(1..),
            size => data = rest.get(size.into()..)?,
        }
    }
}
