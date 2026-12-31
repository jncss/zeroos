//! Hora d'internet: busca un servidor i li demana quina hora és (SNTP, RFC 4330).
//!
//! No envia ni rep res: qui el fa servir li passa l'hora i els missatges.

use crate::{
    dns::{self, Query},
    net,
};
use alloc::{vec, vec::Vec};
use core::{fmt, net::Ipv4Addr};

/// Servidors voluntaris de tot el món: el nom en dona uns quants de propers.
pub const SERVER: &str = "pool.ntp.org";
const PORT: u16 = 123;
const MESSAGE: usize = 48;
/// Versió 4, d'un client.
const REQUEST: u8 = 4 << 3 | 3;
const MODE_SERVER: u8 = 4;

const MAX_ATTEMPTS: u32 = 4;
const ANSWER_WAIT_MS: u64 = 3_000;
/// Espera entre ajustos. El rellotge de la placa es desvia pocs segons al dia.
const ADJUST_WAIT_MS: u64 = 6 * 3_600_000;
const MIN_RETRY_MS: u64 = 60_000;
const MAX_RETRY_MS: u64 = 3_600_000;

/// Segons entre el 1900, d'on compta aquest protocol, i el 1970.
const FROM_1900_TO_1970: u64 = 2_208_988_800;

/// Datagrama per enviar.
pub struct Request {
    pub source_port: u16,
    pub destination: (Ipv4Addr, u16),
    pub content: Vec<u8>,
}

/// Datagrama que ha arribat.
pub struct Reply<'a> {
    pub source: (Ipv4Addr, u16),
    pub destination_port: u16,
    pub content: &'a [u8],
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// S'ha trobat un servidor.
    Server(Ipv4Addr),
    /// Mil·lisegons des del 1970 fins que s'ha engegat la placa.
    BootTime(u64),
    Failed(Failure),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure {
    /// No se sap a qui preguntar els noms.
    NoNameServer,
    NamesSilent(Ipv4Addr),
    NameNotFound,
    NamesRefused(Ipv4Addr, u8),
    TimeSilent(Ipv4Addr),
    TimeRefused(Ipv4Addr),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Failure::NoNameServer => write!(f, "no hi ha cap servidor de noms (DNS)"),
            Failure::NamesSilent(server) => {
                write!(f, "el servidor de noms {server} no contesta")
            }
            Failure::NameNotFound => write!(f, "no s'ha trobat {SERVER}"),
            Failure::NamesRefused(server, code) => {
                write!(f, "el servidor de noms {server} no ho sap (codi {code})")
            }
            Failure::TimeSilent(server) => {
                write!(f, "el servidor d'hora {server} no contesta")
            }
            Failure::TimeRefused(server) => {
                write!(f, "el servidor d'hora {server} ara no la dona")
            }
        }
    }
}

enum State {
    Idle,
    /// Busca l'adreça del servidor.
    Naming {
        port: u16,
        query: Query,
    },
    /// Li demana l'hora.
    Asking {
        server: Ipv4Addr,
        port: u16,
        /// Número a l'atzar que ha de tornar la resposta.
        nonce: [u8; 8],
        sent_at: u64,
    },
}

pub struct Client {
    name_server: Ipv4Addr,
    random: fn() -> u64,
    state: State,
    /// Missatges enviats en aquest estat, i quan toca el pròxim.
    attempts: u32,
    next: u64,
    /// Espera després del pròxim error.
    retry_wait: u64,
}

impl Client {
    pub fn new(name_server: Ipv4Addr, random: fn() -> u64) -> Self {
        Self {
            name_server,
            random,
            state: State::Idle,
            attempts: 0,
            next: 0,
            retry_wait: MIN_RETRY_MS,
        }
    }

    /// Quan s'ha de tornar a cridar `poll`.
    pub fn deadline(&self) -> u64 {
        self.next
    }

    /// Missatge que toca enviar a l'hora `now`, o error si ja no en queden més per provar.
    pub fn poll(&mut self, now: u64) -> Option<Result<Request, Failure>> {
        if now < self.next {
            return None;
        }
        if self.attempts == MAX_ATTEMPTS {
            let failure = match self.state {
                State::Asking { server, .. } => Failure::TimeSilent(server),
                _ => Failure::NamesSilent(self.name_server),
            };
            self.fail(now);
            return Some(Err(failure));
        }
        self.attempts += 1;
        self.next = now + ANSWER_WAIT_MS;

        if let State::Idle = self.state {
            let number = (self.random)();
            self.state = State::Naming {
                port: net::random_port(number),
                query: Query::new(SERVER, (number >> 32) as u16),
            };
        }
        Some(Ok(match &mut self.state {
            State::Idle => unreachable!(),
            State::Naming { port, query } => Request {
                source_port: *port,
                destination: (self.name_server, dns::PORT),
                content: query.message(),
            },
            State::Asking {
                server,
                port,
                nonce,
                sent_at,
            } => {
                // Cada intent és diferent, per saber quant ha trigat la resposta.
                *nonce = (self.random)().to_be_bytes();
                *port = net::random_port((self.random)());
                *sent_at = now;
                let mut content = vec![0; MESSAGE];
                content[0] = REQUEST;
                content[40..].copy_from_slice(nonce);
                Request {
                    source_port: *port,
                    destination: (*server, PORT),
                    content,
                }
            }
        }))
    }

    /// Atén un datagrama. Els que no són la resposta esperada es descarten.
    pub fn receive(&mut self, reply: &Reply, now: u64) -> Option<Outcome> {
        match &self.state {
            State::Naming { port, query }
                if reply.source == (self.name_server, dns::PORT)
                    && reply.destination_port == *port =>
            {
                let failure = match query.answer(reply.content)? {
                    Ok(server) if net::is_host(server) => {
                        self.state = State::Asking {
                            server,
                            port: 0,
                            nonce: [0; 8],
                            sent_at: 0,
                        };
                        (self.attempts, self.next) = (0, now);
                        return Some(Outcome::Server(server));
                    }
                    Ok(_) | Err(dns::Error::NotFound) => Failure::NameNotFound,
                    Err(dns::Error::Refused(code)) => Failure::NamesRefused(self.name_server, code),
                };
                self.fail(now);
                Some(Outcome::Failed(failure))
            }
            State::Asking {
                server,
                port,
                nonce,
                sent_at,
            } if self.attempts > 0
                && reply.source == (*server, PORT)
                && reply.destination_port == *port =>
            {
                let server = *server;
                match read_time(reply.content, nonce, now - sent_at)? {
                    Some(time) => {
                        self.state = State::Idle;
                        (self.attempts, self.next) = (0, now + ADJUST_WAIT_MS);
                        self.retry_wait = MIN_RETRY_MS;
                        Some(Outcome::BootTime(time.saturating_sub(now)))
                    }
                    None => {
                        // Demana que no s'hi insisteixi.
                        self.retry_wait = MAX_RETRY_MS;
                        self.fail(now);
                        Some(Outcome::Failed(Failure::TimeRefused(server)))
                    }
                }
            }
            _ => None,
        }
    }

    /// Ho deixa estar una estona, cada cop més llarga.
    fn fail(&mut self, now: u64) {
        self.state = State::Idle;
        (self.attempts, self.next) = (0, now + self.retry_wait);
        self.retry_wait = (self.retry_wait * 2).min(MAX_RETRY_MS);
    }
}

/// Mil·lisegons des del 1970, si `message` és la resposta a `nonce`, que ha trigat
/// `elapsed` en total. Dona `Some(None)` si el servidor diu que no sap l'hora.
fn read_time(message: &[u8], nonce: &[u8; 8], elapsed: u64) -> Option<Option<u64>> {
    const NOT_SYNCHRONIZED: u8 = 3;
    let message = message.first_chunk::<MESSAGE>()?;
    if message[0] & 0b111 != MODE_SERVER || message[24..32] != *nonce {
        return None;
    }
    let distance = message[1]; // passos fins a un rellotge de referència
    if message[0] >> 6 == NOT_SYNCHRONIZED || !(1..16).contains(&distance) {
        return Some(None);
    }
    let received = timestamp(message, 32)?;
    let answered = timestamp(message, 40)?;
    // Es compta que l'anada i la tornada han trigat igual.
    let on_the_way = elapsed.saturating_sub(answered.saturating_sub(received));
    Some(Some(answered + on_the_way / 2))
}

/// Hora de `message`, en mil·lisegons des del 1970.
fn timestamp(message: &[u8; MESSAGE], offset: usize) -> Option<u64> {
    let word = |i| u32::from_be_bytes([message[i], message[i + 1], message[i + 2], message[i + 3]]);
    let (seconds, fraction) = (word(offset), word(offset + 4));
    if seconds == 0 {
        return None;
    }
    // El comptador torna a començar el 2036: els números petits ja són de després.
    let turn = if seconds < 1 << 31 { 1 << 32 } else { 0 };
    let seconds = (u64::from(seconds) + turn).checked_sub(FROM_1900_TO_1970)?;
    Some(seconds * 1000 + ((u64::from(fraction) * 1000) >> 32))
}
