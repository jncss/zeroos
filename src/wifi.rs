//! Wi-Fi: ordres al firmware del xip.
//!
//! Engega el firmware, busca xarxes i s'hi connecta amb WPA2. Els paquets i les
//! ordres segueixen els drivers de Linux (`brcmfmac`) i de Circle (`ether4330.c`).

pub use crate::chip::Pins;
use crate::{
    chip::Chip,
    emmc, fat,
    net::{self, ETHERNET_HEADER},
    random,
    scan::{self, Event, Network},
    sched,
    settings::Settings,
    timer,
    wpa::{self, Cipher, Handshake, Key},
};
use alloc::{collections::VecDeque, string::String, vec, vec::Vec};
use core::{cmp::Reverse, fmt};

/// Fitxers per a la revisió 2 del 43430, que Broadcom anomena 43436.
const CHIP: (u16, u8) = (43430, 2);
const FIRMWARE: &str = "firmware/brcmfmac43436-sdio.bin";
const SETTINGS: &str = "firmware/brcmfmac43436-sdio.txt";
/// Potències i canals permesos a cada país.
const REGULATIONS: &str = "firmware/brcmfmac43436-sdio.clm_blob";

/// Capçalera de tots els paquets, i la que hi afegeixen les ordres.
const PACKET_HEADER: usize = 12;
const COMMAND_HEADER: usize = 16;
const MAX_PACKET: usize = 2048;
const MAX_PENDING: usize = 64;

/// Missatges per acordar les claus.
const KIND_KEYS: [u8; 2] = [0x88, 0x8E];
const COMMAND_CHANNEL: u8 = 0;
const EVENT_CHANNEL: u8 = 1;
const DATA_CHANNEL: u8 = 2;

const RADIO_UP: u32 = 2;
const SET_INFRASTRUCTURE: u32 = 20;
const SET_PASSIVE_SCAN: u32 = 49;
const DISCONNECT: u32 = 52;
const SET_POWER_SAVING: u32 = 86;
const GET_VARIABLE: u32 = 262;
const SET_VARIABLE: u32 = 263;

/// Avís amb xarxes trobades, i estats amb què arriba.
const EVENT_SCAN_RESULT: u32 = 69;
const SCAN_DONE: u32 = 0;
const SCAN_PARTIAL: u32 = 8;

// Avisos sobre la connexió.
const EVENT_JOINED: u32 = 0;
const EVENT_DEAUTHENTICATED: u32 = 5;
const EVENT_DEAUTHENTICATED_BY_NETWORK: u32 = 6;
const EVENT_DISASSOCIATED: u32 = 11;
const EVENT_DISASSOCIATED_BY_NETWORK: u32 = 12;
const EVENT_LINK: u32 = 16;
const LINK_UP: u16 = 1 << 0;
const EVENTS: [u32; 7] = [
    EVENT_JOINED,
    EVENT_DEAUTHENTICATED,
    EVENT_DEAUTHENTICATED_BY_NETWORK,
    EVENT_DISASSOCIATED,
    EVENT_DISASSOCIATED_BY_NETWORK,
    EVENT_LINK,
    EVENT_SCAN_RESULT,
];

const JOIN_TIMEOUT_MS: u64 = 15_000;
const SEND_TIMEOUT_MS: u64 = 1000;
const COMMAND_TIMEOUT_MS: u64 = 2000;
const SCAN_TIMEOUT_MS: u64 = 10_000;

/// Error, amb el pas en què ha passat.
#[derive(Debug, PartialEq)]
pub struct Error {
    step: &'static str,
    cause: Cause,
}

#[derive(Debug, PartialEq)]
pub enum Cause {
    NoClock,
    /// No respon a la primera ordre.
    NoAnswer,
    Bus(emmc::Error),
    /// Una ordre SDIO ha acabat amb aquests errors.
    Rejected(u32),
    NotReady,
    Unsupported,
    File(fat::Error),
    /// El que s'ha copiat al xip no és igual que l'original.
    Damaged,
    /// El firmware s'ha aturat per un error.
    Halted,
    /// El firmware ha rebutjat una ordre.
    Refused(i32),
    NoRandom,
    /// La xarxa no surt a la cerca.
    NotFound,
    /// La xarxa no accepta WPA2 amb contrasenya.
    NoWpa2,
    /// El punt d'accés ha tallat per aquest motiu, o ha deixat de contestar.
    WrongPassword(Option<u32>),
    /// El punt d'accés no es comporta com el que s'ha trobat.
    Mismatch,
    /// La xarxa ha tallat la connexió, per aquest motiu.
    Disconnected(u32),
}

impl Error {
    /// Si el més probable és que calgui canviar `wifi.txt`.
    pub fn is_settings(&self) -> bool {
        matches!(self.cause, Cause::NoWpa2 | Cause::WrongPassword(_))
    }
}

impl From<emmc::Error> for Cause {
    fn from(error: emmc::Error) -> Self {
        Cause::Bus(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}: ", self.step)?;
        match &self.cause {
            Cause::NoClock => write!(f, "el firmware no dona el rellotge del controlador"),
            Cause::NoAnswer => write!(f, "el xip no respon"),
            Cause::Bus(emmc::Error::Timeout) => write!(f, "ha deixat de respondre"),
            Cause::Bus(emmc::Error::Transfer) => write!(f, "error de transmissio"),
            Cause::Rejected(bits) => write!(f, "rebutjat ({bits:#x})"),
            Cause::NotReady => write!(f, "no acaba"),
            Cause::Unsupported => write!(f, "xip no conegut"),
            Cause::File(error) => write!(f, "{error}"),
            Cause::Damaged => write!(f, "no ha quedat igual que l'original"),
            Cause::Halted => write!(f, "el firmware s'ha aturat"),
            Cause::Refused(status) => write!(f, "el firmware ho rebutja ({status})"),
            Cause::NoRandom => write!(f, "no hi ha numeros a l'atzar"),
            Cause::NotFound => write!(f, "no s'ha trobat la xarxa"),
            Cause::NoWpa2 => write!(f, "la xarxa no accepta WPA2 amb contrasenya"),
            Cause::WrongPassword(Some(reason)) => {
                write!(f, "la xarxa no accepta la contrasenya (motiu {reason})")
            }
            Cause::WrongPassword(None) => {
                write!(f, "la xarxa no accepta la contrasenya (no contesta)")
            }
            Cause::Mismatch => write!(f, "el punt d'acces no es el que s'anunciava"),
            Cause::Disconnected(reason) => write!(f, "la xarxa l'ha tallada (motiu {reason})"),
        }
    }
}

/// Afegeix a un error el pas en què ha passat.
pub trait Step<T> {
    fn step(self, step: &'static str) -> Result<T, Error>;
}

impl<T> Step<T> for Result<T, Cause> {
    fn step(self, step: &'static str) -> Result<T, Error> {
        self.map_err(|cause| Error { step, cause })
    }
}

/// Engega el xip, si cal, i l'identifica. `base_hz` és el resultat de
/// `mailbox::wifi_clock`. S'ha de cridar des d'una tasca.
pub fn identify(base_hz: Option<u32>) -> Result<Chip, Error> {
    Chip::identify(base_hz.ok_or(Cause::NoClock).step("controlador")?)
}

/// Xip amb el firmware en marxa.
pub struct Wifi {
    chip: Chip,
    /// Número del pròxim paquet i de l'última ordre.
    sequence: u8,
    request: u16,
    /// Fins a quin número de paquet deixa enviar el firmware, sense incloure'l.
    window: u8,
    /// El que ha arribat mentre s'esperava una altra cosa.
    pending: VecDeque<Incoming>,
    own_address: [u8; 6],
    connection: Option<Connection>,
}

/// Paquet que no és la resposta a una ordre.
enum Incoming {
    Event(Event),
    /// Trama Ethernet.
    Frame(Vec<u8>),
}

struct Connection {
    access_address: [u8; 6],
    handshake: Handshake,
}

impl Wifi {
    /// Carrega el firmware de la microSD i l'engega. Sense `country` només es poden buscar
    /// xarxes.
    pub fn start(mut chip: Chip, country: Option<[u8; 2]>) -> Result<Self, Error> {
        if (chip.id, chip.revision) != CHIP {
            return Err(Cause::Unsupported).step("firmware");
        }
        let read = |path, step| fat::read(path).map_err(Cause::File).step(step);
        let firmware = read(FIRMWARE, "fitxer .bin")?;
        let settings = read(SETTINGS, "fitxer .txt")?;
        let regulations = read(REGULATIONS, "fitxer .clm_blob")?;

        chip.start(&firmware, &settings)?;
        let mut wifi = Self {
            chip,
            sequence: 0,
            request: 0,
            window: 1,
            pending: VecDeque::new(),
            own_address: [0; 6],
            connection: None,
        };
        wifi.load_regulations(&regulations)
            .step("carrega del .clm_blob")?;
        let address = wifi.variable("cur_etheraddr", 6).step("adreca MAC")?;
        wifi.own_address = core::array::from_fn(|i| address[i]);
        if let Some(country) = country {
            wifi.set_country(country).step("pais")?;
        }
        wifi.start_radio().step("engegada de la radio")?;
        Ok(wifi)
    }

    fn start_radio(&mut self) -> Result<(), Cause> {
        // Que no agrupi els paquets que envia: `receive` els espera d'un en un.
        self.set_variable("bus:txglom", &0u32.to_le_bytes())?;
        // Només els avisos que es fan servir: un bit per a cada un.
        let mut events = [0; 16];
        for event in EVENTS {
            events[event as usize / 8] |= 1 << (event % 8);
        }
        self.set_variable("event_msgs", &events)?;
        self.command(RADIO_UP, true, &0u32.to_le_bytes())?;
        Ok(())
    }

    /// Busca xarxes, i les retorna de més forta a més fluixa. Triga uns segons.
    ///
    /// Només escolta: així es pot fer sense saber el país, del qual depenen els canals i la
    /// potència amb què es pot emetre.
    pub fn scan(&mut self) -> Result<Vec<Network>, Error> {
        self.start_scan().step("cerca de xarxes")?;
        let mut networks = Vec::new();
        let deadline = timer::uptime_ms() + SCAN_TIMEOUT_MS;
        loop {
            let incoming = self.wait(deadline, 5).step("cerca de xarxes")?;
            let Incoming::Event(event) = incoming else {
                continue;
            };
            if event.kind != EVENT_SCAN_RESULT {
                continue;
            }
            match event.status {
                SCAN_PARTIAL => scan::add_results(&mut networks, &event.data),
                SCAN_DONE => break,
                status => return Err(Cause::Refused(status as i32)).step("cerca de xarxes"),
            }
        }
        networks.sort_by_key(|network| Reverse(network.signal));
        Ok(networks)
    }

    fn start_scan(&mut self) -> Result<(), Cause> {
        const VERSION: u32 = 1;
        const START: u16 = 1;
        const NUMBER: u16 = 1;
        const ANY_NETWORK: u8 = 2;
        const PASSIVE: u8 = 1;
        const DEFAULT: u32 = u32::MAX;
        /// Temps a cada canal. Els punts d'accés s'anuncien cada 100 ms, normalment.
        const CHANNEL_MS: u32 = 150;

        self.command(SET_PASSIVE_SCAN, true, &1u32.to_le_bytes())?;
        self.pending.clear(); // d'una cerca anterior
        let mut request = Vec::new();
        request.extend(VERSION.to_le_bytes());
        request.extend(START.to_le_bytes());
        request.extend(NUMBER.to_le_bytes());
        request.extend([0; 4 + 32]); // qualsevol nom
        request.extend([0xFF; 6]); // qualsevol punt d'accés
        request.extend([ANY_NETWORK, PASSIVE]);
        request.extend(DEFAULT.to_le_bytes()); // preguntes a cada canal
        request.extend(DEFAULT.to_le_bytes()); // temps, si es pregunta
        request.extend(CHANNEL_MS.to_le_bytes());
        request.extend(DEFAULT.to_le_bytes()); // temps al canal propi
        request.extend([0; 4]); // tots els canals
        self.set_variable("escan", &request)
    }

    fn set_country(&mut self, [a, b]: [u8; 2]) -> Result<(), Cause> {
        // Cada país té diverses taules. La 0 és la que fa servir Linux amb aquest xip; amb
        // -1, la tria el firmware.
        let mut set = |table: i32| {
            let mut value = Vec::from([a, b, 0, 0]);
            value.extend(table.to_le_bytes());
            value.extend([a, b, 0, 0]);
            self.set_variable("country", &value)
        };
        set(0).or_else(|_| set(-1))
    }

    /// Busca la xarxa de `settings` i s'hi connecta. Retorna on s'ha connectat.
    pub fn connect(&mut self, settings: &Settings) -> Result<Network, Error> {
        const SCANS: usize = 3; // en una sola passada, alguna es pot escapar
        const STEP: &str = "connexio a la xarxa";
        let mut found = None;
        for _ in 0..SCANS {
            let networks = self.scan()?;
            found = networks
                .into_iter()
                .find(|network| network.name == settings.name);
            if found.is_some() {
                break;
            }
        }
        let network = found.ok_or(Cause::NotFound).step(STEP)?;
        let result = self.join(&network, &settings.password);
        if result.is_err() {
            self.connection = None;
            let _ = self.command(DISCONNECT, true, &[]);
        }
        result.step(STEP)?;
        Ok(network)
    }

    fn join(&mut self, network: &Network, password: &str) -> Result<(), Cause> {
        let handshake = Handshake::new(
            wpa::master_key(password, &network.name),
            self.own_address,
            network.address,
            network.rsn.as_deref().unwrap_or_default(),
        );
        let handshake = handshake.ok_or(Cause::NoWpa2)?;
        self.set_security(&handshake)?;
        self.connection = Some(Connection {
            access_address: network.address,
            handshake,
        });
        self.pending.clear();
        self.start_join(network)?;

        let deadline = timer::uptime_ms() + JOIN_TIMEOUT_MS;
        let mut is_joined = false;
        loop {
            let result = self.wait(deadline, 2).and_then(|incoming| match incoming {
                Incoming::Event(event) if event.kind == EVENT_JOINED => match event.status {
                    0 => {
                        is_joined = true;
                        Ok(())
                    }
                    3 => Err(Cause::NotFound),
                    status => Err(Cause::Refused(status as i32)),
                },
                incoming => self.handle(incoming).map(|_| ()),
            });
            let handshake = self.connection.as_ref().map(|c| &c.handshake);
            match result {
                Ok(()) if is_joined && handshake.is_some_and(Handshake::is_complete) => {
                    return Ok(());
                }
                Ok(()) => {}
                // Si la contrasenya no és bona, el punt d'accés no diu res: deixa de
                // contestar enmig de la negociació, o talla.
                Err(cause) if handshake.is_some_and(|h| h.has_started() && !h.is_complete()) => {
                    return Err(match cause {
                        Cause::Disconnected(reason) => Cause::WrongPassword(Some(reason)),
                        Cause::NotReady => Cause::WrongPassword(None),
                        cause => cause,
                    });
                }
                Err(cause) => return Err(cause),
            }
        }
    }

    /// Diu al firmware quina seguretat ha de fer servir. Les claus les acorda el kernel.
    fn set_security(&mut self, handshake: &Handshake) -> Result<(), Cause> {
        const WPA2_PASSWORD: u32 = 1 << 7;
        const TKIP: u32 = 1 << 1;
        const AES: u32 = 1 << 2;
        let ciphers = match handshake.group_cipher() {
            Cipher::Tkip => AES | TKIP,
            Cipher::Ccmp => AES,
        };
        self.command(SET_INFRASTRUCTURE, true, &1u32.to_le_bytes())?;
        self.command(SET_POWER_SAVING, true, &0u32.to_le_bytes())?;
        // Opcionals, perquè no tots els firmwares les coneixen: no canviar de punt d'accés tot
        // sol, no negociar les claus i no protegir els avisos de la xarxa.
        for (name, value) in [("roam_off", 1u32), ("sup_wpa", 0), ("mfp", 0)] {
            match self.set_variable(name, &value.to_le_bytes()) {
                Ok(()) | Err(Cause::Refused(_)) => {}
                Err(cause) => return Err(cause),
            }
        }
        self.set_variable("wpaie", &handshake.own_element())?;
        for (name, value) in [("auth", 0), ("wsec", ciphers), ("wpa_auth", WPA2_PASSWORD)] {
            self.set_variable(name, &value.to_le_bytes())?;
        }
        Ok(())
    }

    fn start_join(&mut self, network: &Network) -> Result<(), Cause> {
        const DEFAULT: u32 = u32::MAX;
        let mut request = Vec::new();
        request.extend((network.name.len() as u32).to_le_bytes());
        request.extend(network.name.as_bytes());
        request.resize(4 + 32, 0);
        // Com l'ha de buscar: tipus, preguntes i temps.
        request.extend([0xFF, 0, 0, 0]);
        for _ in 0..4 {
            request.extend(DEFAULT.to_le_bytes());
        }
        request.extend(network.address);
        request.extend([0; 2]);
        request.extend([0; 4]); // a tots els canals
        self.set_variable("join", &request)
    }

    /// Espera una trama de la xarxa fins a l'hora `deadline`, i mentrestant manté la connexió.
    /// Falla si es talla.
    pub fn receive_frame(&mut self, deadline: u64) -> Result<Option<Vec<u8>>, Error> {
        let result = self.poll_frame(deadline);
        self.close_on_error(result)
    }

    /// Envia una trama Ethernet sencera. Falla si s'ha tallat la connexió.
    pub fn send_frame(&mut self, frame: &[u8]) -> Result<(), Error> {
        let result = self.transmit(frame);
        self.close_on_error(result)
    }

    fn close_on_error<T>(&mut self, result: Result<T, Cause>) -> Result<T, Error> {
        if result.is_err() {
            self.connection = None;
            let _ = self.command(DISCONNECT, true, &[]);
        }
        result.step("connexio")
    }

    fn poll_frame(&mut self, deadline: u64) -> Result<Option<Vec<u8>>, Cause> {
        while let Some(incoming) = self.poll(deadline, 5)? {
            if let Some(frame) = self.handle(incoming)? {
                return Ok(Some(frame));
            }
        }
        Ok(None)
    }

    /// Atén un avís o una trama, i retorna les trames que no són de la connexió. Falla si
    /// s'ha tallat.
    fn handle(&mut self, incoming: Incoming) -> Result<Option<Vec<u8>>, Cause> {
        match incoming {
            Incoming::Event(event) => match event.kind {
                EVENT_LINK if event.flags & LINK_UP != 0 => Ok(None),
                EVENT_DEAUTHENTICATED
                | EVENT_DEAUTHENTICATED_BY_NETWORK
                | EVENT_DISASSOCIATED
                | EVENT_DISASSOCIATED_BY_NETWORK
                | EVENT_LINK => Err(Cause::Disconnected(event.reason)),
                _ => Ok(None),
            },
            Incoming::Frame(frame) => match frame.split_at_checked(ETHERNET_HEADER) {
                Some((header, message)) if header[12..] == KIND_KEYS => {
                    self.receive_keys(&header[6..12], message)?;
                    Ok(None)
                }
                _ => Ok(Some(frame)),
            },
        }
    }

    /// Atén un missatge de la negociació de claus.
    fn receive_keys(&mut self, source: &[u8], message: &[u8]) -> Result<(), Cause> {
        let Some(connection) = &mut self.connection else {
            return Ok(());
        };
        let access_address = connection.access_address;
        if source != access_address {
            return Ok(());
        }
        let nonce = random::bytes().ok_or(Cause::NoRandom)?;
        let outcome = connection
            .handshake
            .receive(message, nonce)
            .map_err(|wpa::Error::Mismatch| Cause::Mismatch)?;
        if let Some(reply) = outcome.reply {
            let own_address = self.own_address;
            self.transmit(&net::ethernet(
                access_address,
                own_address,
                KIND_KEYS,
                &reply,
            ))?;
        }
        if !outcome.keys.is_empty() {
            // La resposta ha de sortir abans del canvi de claus.
            sched::sleep_ms(20);
        }
        for key in &outcome.keys {
            self.set_key(key, access_address)?;
        }
        Ok(())
    }

    fn set_key(&mut self, key: &Key, access_address: [u8; 6]) -> Result<(), Cause> {
        const ALGORITHM_TKIP: u32 = 2;
        const ALGORITHM_CCMP: u32 = 4;
        const SHARED: u32 = 1 << 1;
        let (index, bytes, flags, sequence, address) = match key {
            Key::Pair(key) => (0, &key[..], 0, None, access_address),
            Key::Group {
                index,
                key,
                sequence,
            } => (*index, &key[..], SHARED, Some(sequence), [0; 6]),
        };
        let algorithm = match bytes.len() {
            16 => ALGORITHM_CCMP,
            _ => ALGORITHM_TKIP,
        };
        let mut value = Vec::with_capacity(164);
        value.extend((index as u32).to_le_bytes());
        value.extend((bytes.len() as u32).to_le_bytes());
        value.extend(bytes);
        value.resize(8 + 32 + 72, 0);
        value.extend(algorithm.to_le_bytes());
        value.extend(flags.to_le_bytes());
        value.extend([0; 12]);
        value.extend((sequence.is_some() as u32).to_le_bytes());
        value.extend([0; 4]);
        // Número de l'últim paquet: primer els 32 bits alts, i després els 16 baixos.
        let sequence = sequence.copied().unwrap_or_default();
        value.extend(&sequence[2..]);
        value.extend(&sequence[..2]);
        value.extend([0; 10]);
        value.extend(address);
        value.extend([0; 2]);
        self.set_variable("wsec_key", &value)
    }

    fn transmit(&mut self, frame: &[u8]) -> Result<(), Cause> {
        const VERSION: u8 = 2 << 4;
        let mut body = Vec::with_capacity(4 + frame.len());
        body.extend([VERSION, 0, 0, 0]);
        body.extend(frame);

        // El firmware diu quants paquets més hi caben a cada paquet que envia.
        let deadline = timer::uptime_ms() + SEND_TIMEOUT_MS;
        while !(1..0x80).contains(&self.window.wrapping_sub(self.sequence)) {
            match self.receive()? {
                Some((channel, packet)) => self.keep(channel, &packet),
                None if timer::uptime_ms() > deadline => return Err(Cause::NotReady),
                None => sched::sleep_ms(1),
            }
        }
        self.send(DATA_CHANNEL, &body)
    }

    /// Espera un avís o una trama, i falla si no n'arriba cap abans de l'hora `deadline`.
    fn wait(&mut self, deadline: u64, interval_ms: u64) -> Result<Incoming, Cause> {
        self.poll(deadline, interval_ms)?.ok_or(Cause::NotReady)
    }

    /// Espera un avís o una trama fins a l'hora `deadline`, mirant si n'hi ha cada
    /// `interval_ms`.
    fn poll(&mut self, deadline: u64, interval_ms: u64) -> Result<Option<Incoming>, Cause> {
        loop {
            if let Some(incoming) = self.pending.pop_front() {
                return Ok(Some(incoming));
            }
            if timer::uptime_ms() >= deadline {
                return Ok(None);
            }
            match self.receive()? {
                Some((channel, packet)) => self.keep(channel, &packet),
                None => {
                    self.chip.check_firmware()?;
                    sched::sleep_ms(interval_ms);
                }
            }
        }
    }

    /// Guarda un paquet per a `wait`. Si n'hi ha massa, es perd.
    fn keep(&mut self, channel: u8, packet: &[u8]) {
        if self.pending.len() >= MAX_PENDING {
            return;
        }
        self.pending.extend(match channel {
            EVENT_CHANNEL => Event::parse(packet).map(Incoming::Event),
            DATA_CHANNEL => scan::frame(packet).map(|frame| Incoming::Frame(frame.to_vec())),
            _ => None,
        });
    }

    pub fn mac_address(&self) -> [u8; 6] {
        self.own_address
    }

    /// Versió del firmware, tal com la dona: una línia de text llarga.
    pub fn version(&mut self) -> Result<String, Error> {
        let value = self.variable("ver", 128).step("versio")?;
        let end = value.iter().position(|&byte| byte == 0 || byte == b'\n');
        let line = &value[..end.unwrap_or(value.len())];
        Ok(String::from_utf8_lossy(line).into_owned())
    }

    fn load_regulations(&mut self, data: &[u8]) -> Result<(), Cause> {
        const PART: usize = 1400;
        const VERSION: u16 = 1 << 12;
        const FIRST: u16 = 1 << 1;
        const LAST: u16 = 1 << 2;
        const KIND: u16 = 2;
        let parts = data.chunks(PART).count();
        for (number, part) in data.chunks(PART).enumerate() {
            let mut flags = VERSION;
            if number == 0 {
                flags |= FIRST;
            }
            if number == parts - 1 {
                flags |= LAST;
            }
            let mut value = Vec::with_capacity(12 + part.len());
            value.extend(flags.to_le_bytes());
            value.extend(KIND.to_le_bytes());
            value.extend((part.len() as u32).to_le_bytes());
            value.extend([0; 4]); // CRC, que no es fa servir
            value.extend(part);
            self.set_variable("clmload", &value)?;
        }
        Ok(())
    }

    /// Llegeix `size` bytes d'una variable del firmware.
    fn variable(&mut self, name: &str, size: usize) -> Result<Vec<u8>, Cause> {
        let mut data = Vec::from(name);
        data.push(0);
        data.resize(data.len().max(size), 0);
        let mut value = self.command(GET_VARIABLE, false, &data)?;
        value.resize(size, 0);
        Ok(value)
    }

    fn set_variable(&mut self, name: &str, value: &[u8]) -> Result<(), Cause> {
        let mut data = Vec::from(name);
        data.push(0);
        data.extend(value);
        self.command(SET_VARIABLE, true, &data).map(|_| ())
    }

    /// Envia una ordre i n'espera la resposta.
    fn command(&mut self, code: u32, is_set: bool, data: &[u8]) -> Result<Vec<u8>, Cause> {
        const SET: u16 = 1 << 1;
        self.request = self.request.wrapping_add(1);
        let mut body = Vec::with_capacity(COMMAND_HEADER + data.len());
        body.extend(code.to_le_bytes());
        body.extend((data.len() as u32).to_le_bytes());
        body.extend((if is_set { SET } else { 0 }).to_le_bytes());
        body.extend(self.request.to_le_bytes());
        body.extend([0; 4]); // resultat
        body.extend(data);
        self.send(COMMAND_CHANNEL, &body)?;

        let deadline = timer::uptime_ms() + COMMAND_TIMEOUT_MS;
        loop {
            let expired = timer::uptime_ms() > deadline;
            match self.receive()? {
                Some((COMMAND_CHANNEL, mut reply)) if reply.len() >= COMMAND_HEADER => {
                    if reply[10..12] == self.request.to_le_bytes() {
                        let status = [reply[12], reply[13], reply[14], reply[15]];
                        return match i32::from_le_bytes(status) {
                            0 => Ok(reply.split_off(COMMAND_HEADER)),
                            status => Err(Cause::Refused(status)),
                        };
                    }
                }
                Some((channel, packet)) => self.keep(channel, &packet),
                None if expired => return Err(Cause::NotReady),
                None => {
                    self.chip.check_firmware()?;
                    sched::sleep_ms(1);
                }
            }
        }
    }

    fn send(&mut self, channel: u8, body: &[u8]) -> Result<(), Cause> {
        let size = PACKET_HEADER + body.len();
        assert!(size <= MAX_PACKET, "paquet massa llarg");
        let mut packet = Vec::with_capacity(size.next_multiple_of(4));
        packet.extend((size as u16).to_le_bytes());
        packet.extend((!(size as u16)).to_le_bytes());
        packet.extend([self.sequence, channel, 0, PACKET_HEADER as u8]);
        packet.extend([0; 4]);
        packet.extend(body);
        packet.resize(size.next_multiple_of(4), 0);
        self.sequence = self.sequence.wrapping_add(1);
        self.chip.write_packet(&packet)
    }

    /// Canal i contingut del pròxim paquet, si n'hi ha cap.
    fn receive(&mut self) -> Result<Option<(u8, Vec<u8>)>, Cause> {
        let mut header = [0; PACKET_HEADER];
        self.chip.read_packet(&mut header)?;
        let size = u16::from_le_bytes([header[0], header[1]]);
        let inverted = u16::from_le_bytes([header[2], header[3]]);
        if size == 0 && inverted == 0 {
            return Ok(None);
        }
        let channel = header[5] & 0xF;
        let start = header[7] as usize; // on comença el contingut
        let window = header[9];
        let size = size as usize;
        let is_valid = inverted == !(size as u16) && (PACKET_HEADER..=MAX_PACKET).contains(&size);
        if !is_valid {
            self.chip.discard_packet()?;
            return Ok(None);
        }
        self.window = window;
        let mut rest = vec![0; (size - PACKET_HEADER).next_multiple_of(4)];
        if !rest.is_empty() {
            self.chip.read_packet(&mut rest)?;
        }
        rest.truncate(size - PACKET_HEADER);
        let skipped = start.saturating_sub(PACKET_HEADER).min(rest.len());
        Ok(Some((channel, rest.split_off(skipped))))
    }
}
