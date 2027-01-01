//! Wi-Fi: commands to the chip firmware.
//!
//! Starts the firmware, scans for networks and joins them with WPA2. Packets and commands
//! follow the drivers from Linux (`brcmfmac`) and Circle (`ether4330.c`).

pub use crate::chip::Pins;
use crate::{
    chip::Chip,
    emmc, fat,
    link::{self, Adapter},
    mdns,
    net::{self, ETHERNET_HEADER},
    random,
    scan::{self, Event, Network},
    sched,
    settings::Login,
    timer,
    wpa::{self, Cipher, Handshake, Key},
};
use alloc::{collections::VecDeque, format, string::String, vec, vec::Vec};
use core::{cmp::Reverse, fmt};

/// The chips of the Zero 2 W. Both say that they are a 43430.
const MODELS: [Model; 2] = [
    // 43436S
    Model {
        id: 43430,
        revision: 1,
        firmware: "system/wifi/brcmfmac43436s-sdio.bin",
        settings: "system/wifi/brcmfmac43436s-sdio.txt",
        regulations: None,
    },
    // 43436 and 43436P
    Model {
        id: 43430,
        revision: 2,
        firmware: "system/wifi/brcmfmac43436-sdio.bin",
        settings: "system/wifi/brcmfmac43436-sdio.txt",
        regulations: Some("system/wifi/brcmfmac43436-sdio.clm_blob"),
    },
];

/// A chip, and the files that it needs from the card.
struct Model {
    id: u16,
    revision: u8,
    firmware: &'static str,
    settings: &'static str,
    /// Power and channels allowed in each country, unless the firmware already has them.
    regulations: Option<&'static str>,
}

/// Header of all packets, and the one that commands add.
const PACKET_HEADER: usize = 12;
const COMMAND_HEADER: usize = 16;
const MAX_PACKET: usize = 2048;
const MAX_PENDING: usize = 64;

/// Messages to agree on the keys.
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

/// Event with networks found, and the statuses it comes with.
const EVENT_SCAN_RESULT: u32 = 69;
const SCAN_DONE: u32 = 0;
const SCAN_PARTIAL: u32 = 8;

// Events about the connection.
const EVENT_JOINED: u32 = 0;
const EVENT_AUTHENTICATED: u32 = 3;
const EVENT_DEAUTHENTICATED: u32 = 5;
const EVENT_DEAUTHENTICATED_BY_NETWORK: u32 = 6;
const EVENT_ASSOCIATED: u32 = 7;
const EVENT_DISASSOCIATED: u32 = 11;
const EVENT_DISASSOCIATED_BY_NETWORK: u32 = 12;
const EVENT_LINK: u32 = 16;
const LINK_UP: u16 = 1 << 0;
const EVENTS: [u32; 9] = [
    EVENT_JOINED,
    EVENT_AUTHENTICATED,
    EVENT_ASSOCIATED,
    EVENT_DEAUTHENTICATED,
    EVENT_DEAUTHENTICATED_BY_NETWORK,
    EVENT_DISASSOCIATED,
    EVENT_DISASSOCIATED_BY_NETWORK,
    EVENT_LINK,
    EVENT_SCAN_RESULT,
];

/// Time for the access point to start agreeing on the keys, and to finish.
const ADMISSION_TIMEOUT_MS: u64 = 5_000;
const JOIN_TIMEOUT_MS: u64 = 15_000;
const SEND_TIMEOUT_MS: u64 = 1000;
const COMMAND_TIMEOUT_MS: u64 = 2000;
const SCAN_TIMEOUT_MS: u64 = 10_000;

/// Error, with the step in which it happened.
#[derive(Debug, PartialEq)]
pub struct Error {
    step: &'static str,
    cause: Cause,
}

#[derive(Debug, PartialEq)]
pub enum Cause {
    NoClock,
    /// It does not answer the first command.
    NoAnswer,
    Bus(emmc::Error),
    /// An SDIO command ended with these errors.
    Rejected(u32),
    NotReady,
    Unsupported,
    File(fat::Error),
    /// What was copied to the chip is not identical to the original.
    Damaged,
    /// The firmware has halted because of an error.
    Halted,
    /// The firmware has rejected a command.
    Refused(i32),
    NoRandom,
    /// The access point has not let it in, in this step, with this status and reason.
    NotAdmitted(&'static str, u32, u32),
    /// The access point has let it in, but it does not start agreeing on the keys.
    NoKeys,
    /// The network does not show up in the scan.
    NotFound,
    /// The network does not accept WPA2 with a password.
    NoWpa2,
    /// The access point disconnected for this reason, or stopped answering.
    WrongPassword(Option<u32>),
    /// The access point does not behave like the one that was found.
    Mismatch,
    /// The network closed the connection, for this reason.
    Disconnected(u32),
}

impl Error {
    /// Whether `settings.txt` most likely needs to be changed.
    pub fn is_settings(&self) -> bool {
        matches!(self.cause, Cause::NoWpa2 | Cause::WrongPassword(_))
    }

    /// Whether the network in the settings is nowhere to be seen.
    pub fn is_not_found(&self) -> bool {
        matches!(self.cause, Cause::NotFound)
    }

    /// Whether the chip may start if it is turned off and on again.
    pub fn is_temporary(&self) -> bool {
        !matches!(
            self.cause,
            Cause::NoClock | Cause::Unsupported | Cause::File(_)
        )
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
            Cause::NoClock => write!(f, "the firmware does not give the controller clock"),
            Cause::NoAnswer => write!(f, "the chip does not answer"),
            Cause::Bus(emmc::Error::Timeout) => write!(f, "it has stopped answering"),
            Cause::Bus(emmc::Error::Transfer) => write!(f, "transmission error"),
            Cause::Rejected(bits) => write!(f, "rejected ({bits:#x})"),
            Cause::NotReady => write!(f, "it does not finish"),
            Cause::Unsupported => write!(f, "unknown chip"),
            Cause::File(error) => write!(f, "{error}"),
            Cause::Damaged => write!(f, "it is not identical to the original"),
            Cause::Halted => write!(f, "the firmware has halted"),
            Cause::Refused(status) => write!(f, "the firmware rejects it ({status})"),
            Cause::NotAdmitted(step, status, reason) => {
                write!(f, "{step} failed (status {status}, reason {reason})")
            }
            Cause::NoKeys => write!(f, "the access point does not start the key handshake"),
            Cause::NoRandom => write!(f, "there are no random numbers"),
            Cause::NotFound => write!(f, "the network was not found"),
            Cause::NoWpa2 => write!(f, "the network does not accept WPA2 with a password"),
            Cause::WrongPassword(Some(reason)) => {
                write!(
                    f,
                    "the network does not accept the password (reason {reason})"
                )
            }
            Cause::WrongPassword(None) => {
                write!(f, "the network does not accept the password (no answer)")
            }
            Cause::Mismatch => write!(f, "the access point is not the announced one"),
            Cause::Disconnected(reason) => write!(f, "the network closed it (reason {reason})"),
        }
    }
}

/// What went wrong in a step of joining, if anything did.
fn failed_step(step: &'static str, event: &Event) -> Option<Cause> {
    (event.status != 0).then_some(Cause::NotAdmitted(step, event.status, event.reason))
}

/// Adds to an error the step in which it happened.
pub trait Step<T> {
    fn step(self, step: &'static str) -> Result<T, Error>;
}

impl<T> Step<T> for Result<T, Cause> {
    fn step(self, step: &'static str) -> Result<T, Error> {
        self.map_err(|cause| Error { step, cause })
    }
}

/// Starts the chip, after having it turned off for `off_ms`, and identifies it. `base_hz` is
/// the result of `mailbox::wifi_clock`. Must be called from a task.
pub fn identify(base_hz: Option<u32>, off_ms: u64) -> Result<Chip, Error> {
    Chip::identify(base_hz.ok_or(Cause::NoClock).step("controller")?, off_ms)
}

/// Chip with the firmware running.
pub struct Wifi {
    chip: Chip,
    /// Number of the next packet and of the last command.
    sequence: u8,
    request: u16,
    /// Up to which packet number the firmware allows sending, not included.
    window: u8,
    /// Packets that could not be understood.
    damaged: usize,
    /// What has arrived while waiting for something else.
    pending: VecDeque<Incoming>,
    own_address: [u8; 6],
    connection: Option<Connection>,
    /// Scan going on while connected.
    search: Option<Search>,
}

/// Packet that is not the response to a command.
enum Incoming {
    Event(Event),
    /// Ethernet frame.
    Frame(Vec<u8>),
}

/// Scan that does not hold up the connection.
struct Search {
    networks: Vec<Network>,
    deadline: u64,
    /// Once it is over, how it went.
    end: Option<Result<(), Cause>>,
}

struct Connection {
    access_address: [u8; 6],
    handshake: Handshake,
}

impl Adapter for Wifi {
    fn mac_address(&self) -> [u8; 6] {
        self.own_address
    }

    /// Sends a whole Ethernet frame. Fails if the connection has been lost.
    fn send_frame(&mut self, frame: &[u8]) -> Result<(), Error> {
        let result = self.transmit(frame);
        self.close_on_error(result)
    }

    /// Waits for a frame from the network until time `deadline`, keeping the connection
    /// alive meanwhile. Fails if it is lost.
    fn receive_frame(&mut self, deadline: u64) -> Result<Option<Vec<u8>>, Error> {
        let result = self.poll_frame(deadline);
        self.close_on_error(result)
    }

    /// Says goodbye to the network. Otherwise, the access point would take the board as
    /// connected for some time, and might not answer when it wants to join again.
    fn leave(&mut self) {
        self.disconnect();
    }

    fn attend(&mut self, is_scan_wanted: bool, is_signal_wanted: bool) {
        if is_scan_wanted {
            self.begin_scan();
        }
        if let Some(result) = self.take_networks() {
            link::scanned(result.map_err(|error| format!("{error}")));
        }
        if is_signal_wanted && let Some(signal) = self.signal() {
            link::set_signal(signal);
        }
    }
}

impl Wifi {
    /// Loads the firmware from the microSD card and starts it. Without `country` it is only
    /// possible to scan for networks.
    pub fn start(mut chip: Chip, country: Option<[u8; 2]>) -> Result<Self, Error> {
        let mut models = MODELS.iter();
        let model = models.find(|model| (model.id, model.revision) == (chip.id, chip.revision));
        let model = model.ok_or(Cause::Unsupported).step("firmware")?;
        let read = |path| fat::read(path).map_err(Cause::File).step(path);
        let firmware = read(model.firmware)?;
        let settings = read(model.settings)?;
        let regulations = model.regulations.map(read).transpose()?;

        chip.start(&firmware, &settings)?;
        let mut wifi = Self {
            chip,
            sequence: 0,
            request: 0,
            window: 1,
            damaged: 0,
            pending: VecDeque::new(),
            own_address: [0; 6],
            connection: None,
            search: None,
        };
        let result = wifi.prepare(regulations.as_deref(), country);
        if result.is_err() {
            let (sent, window, damaged) = (wifi.sequence, wifi.window, wifi.damaged);
            match wifi.chip.state() {
                Ok(state) => {
                    detail!(
                        "wifi",
                        "state: {state}; sent {sent}, up to {window}, {damaged} damaged"
                    )
                }
                Err(_) => detail!("wifi", "state: the chip does not answer"),
            }
        }
        result.map(|()| wifi)
    }

    /// First commands to the firmware.
    fn prepare(
        &mut self,
        regulations: Option<&[u8]>,
        country: Option<[u8; 2]>,
    ) -> Result<(), Error> {
        if let Some(regulations) = regulations {
            self.load_regulations(regulations).step(".clm_blob load")?;
        }
        let address = self.variable("cur_etheraddr", 6).step("MAC address")?;
        self.own_address = core::array::from_fn(|i| address[i]);
        if let Some(country) = country {
            self.set_country(country).step("country")?;
        }
        self.start_radio().step("radio start")
    }

    fn start_radio(&mut self) -> Result<(), Cause> {
        // Do not group the packets it sends: `receive` expects them one by one.
        self.set_variable("bus:txglom", &0u32.to_le_bytes())?;
        // Only the events that are used: one bit for each.
        let mut events = [0; 16];
        for event in EVENTS {
            events[event as usize / 8] |= 1 << (event % 8);
        }
        self.set_variable("event_msgs", &events)?;
        self.command(RADIO_UP, true, &0u32.to_le_bytes())?;
        Ok(())
    }

    /// Scans for networks, and returns them from strongest to weakest. It takes a few
    /// seconds.
    ///
    /// It only listens: this way it can be done without knowing the country, which
    /// determines the channels and the power allowed for transmitting.
    pub fn scan(&mut self) -> Result<Vec<Network>, Error> {
        self.pending.clear(); // from a previous scan
        self.start_scan().step("network scan")?;
        let mut networks = Vec::new();
        let deadline = timer::uptime_ms() + SCAN_TIMEOUT_MS;
        loop {
            let incoming = self.wait(deadline, 5).step("network scan")?;
            let Incoming::Event(event) = incoming else {
                continue;
            };
            if event.kind != EVENT_SCAN_RESULT {
                continue;
            }
            match event.status {
                SCAN_PARTIAL => scan::add_results(&mut networks, &event.data),
                SCAN_DONE => break,
                status => return Err(Cause::Refused(status as i32)).step("network scan"),
            }
        }
        networks.sort_by_key(|network| Reverse(network.signal));
        Ok(networks)
    }

    /// Starts a scan that does not hold up the connection: it goes on while `receive_frame` is
    /// called, and `take_networks` gives the result.
    fn begin_scan(&mut self) {
        let end = self.start_scan().err().map(Err);
        self.search = Some(Search {
            networks: Vec::new(),
            deadline: timer::uptime_ms() + SCAN_TIMEOUT_MS,
            end,
        });
    }

    /// The networks found by `begin_scan`, from strongest to weakest, once it is over.
    fn take_networks(&mut self) -> Option<Result<Vec<Network>, Error>> {
        let is_over = self
            .search
            .as_ref()
            .is_some_and(|search| search.end.is_some() || timer::uptime_ms() >= search.deadline);
        let search = self.search.take_if(|_| is_over)?;
        let result = search.end.unwrap_or(Err(Cause::NotReady));
        let mut networks = search.networks;
        networks.sort_by_key(|network| Reverse(network.signal));
        Some(result.map(|()| networks).step("network scan"))
    }

    /// Strength of the signal of the network it is connected to, in dBm.
    fn signal(&mut self) -> Option<i16> {
        const GET_SIGNAL: u32 = 127;
        // The answer goes in the place of the first number.
        let value = self.command(GET_SIGNAL, false, &[0; 12]).ok()?;
        let signal = i32::from_le_bytes(*value.first_chunk()?);
        i16::try_from(signal).ok().filter(|signal| *signal < 0)
    }

    fn start_scan(&mut self) -> Result<(), Cause> {
        const VERSION: u32 = 1;
        const START: u16 = 1;
        const NUMBER: u16 = 1;
        const ANY_NETWORK: u8 = 2;
        const PASSIVE: u8 = 1;
        const DEFAULT: u32 = u32::MAX;
        /// Time on each channel. Access points normally announce themselves every 100 ms.
        const CHANNEL_MS: u32 = 150;

        self.command(SET_PASSIVE_SCAN, true, &1u32.to_le_bytes())?;
        let mut request = Vec::new();
        request.extend(VERSION.to_le_bytes());
        request.extend(START.to_le_bytes());
        request.extend(NUMBER.to_le_bytes());
        request.extend([0; 4 + 32]); // any name
        request.extend([0xFF; 6]); // any access point
        request.extend([ANY_NETWORK, PASSIVE]);
        request.extend(DEFAULT.to_le_bytes()); // probes on each channel
        request.extend(DEFAULT.to_le_bytes()); // time, if probing
        request.extend(CHANNEL_MS.to_le_bytes());
        request.extend(DEFAULT.to_le_bytes()); // time on the home channel
        request.extend([0; 4]); // all channels
        self.set_variable("escan", &request)
    }

    fn set_country(&mut self, [a, b]: [u8; 2]) -> Result<(), Cause> {
        // Each country has several tables. 0 is the one used by Linux with this chip;
        // with -1, the firmware chooses it.
        let mut set = |table: i32| {
            let mut value = Vec::from([a, b, 0, 0]);
            value.extend(table.to_le_bytes());
            value.extend([a, b, 0, 0]);
            self.set_variable("country", &value)
        };
        set(0).or_else(|_| set(-1))
    }

    /// Finds the network in `settings` and joins it. Returns where it has connected.
    pub fn connect(&mut self, login: &Login) -> Result<Network, Error> {
        const SCANS: usize = 3; // some may be missed in a single pass
        // The access point may not answer the first time: if the board was unplugged, it
        // still takes it as connected.
        const JOINS: usize = 3;
        const RETRY_MS: u64 = 500;
        const STEP: &str = "network connection";
        let mut found = None;
        for _ in 0..SCANS {
            let networks = self.scan()?;
            found = networks
                .into_iter()
                .find(|network| network.name == login.ssid);
            if found.is_some() {
                break;
            }
        }
        let network = found.ok_or(Cause::NotFound).step(STEP)?;
        for attempt in 1.. {
            let Err(cause) = self.join(&network, &login.password) else {
                break;
            };
            self.disconnect();
            let is_temporary = matches!(
                cause,
                Cause::Refused(_) | Cause::NotAdmitted(..) | Cause::NotReady | Cause::NoKeys
            );
            let error = Err(cause).step(STEP);
            if !is_temporary || attempt == JOINS {
                return error;
            }
            if let Err(error) = error {
                warning!("wifi", "{error}; trying again");
            }
            sched::sleep_ms(RETRY_MS);
        }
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

        let start = timer::uptime_ms();
        let mut is_joined = false;
        let mut failure = None;
        loop {
            let handshake = self.connection.as_ref().map(|c| &c.handshake);
            let timeout = match handshake.is_some_and(Handshake::has_started) {
                true => JOIN_TIMEOUT_MS,
                false => ADMISSION_TIMEOUT_MS,
            };
            let result = self
                .wait(start + timeout, 2)
                .and_then(|incoming| match incoming {
                    Incoming::Event(event) if event.kind == EVENT_JOINED => match event.status {
                        0 => {
                            is_joined = true;
                            Ok(())
                        }
                        3 => Err(Cause::NotFound),
                        status => Err(failure.take().unwrap_or(Cause::Refused(status as i32))),
                    },
                    // Only the final result counts: the firmware may insist on its own.
                    Incoming::Event(event) if event.kind == EVENT_AUTHENTICATED => {
                        failure = failed_step("authentication", &event);
                        Ok(())
                    }
                    Incoming::Event(event) if event.kind == EVENT_ASSOCIATED => {
                        failure = failed_step("association", &event);
                        Ok(())
                    }
                    incoming => self.handle(incoming).map(|_| ()),
                });
            let handshake = self.connection.as_ref().map(|c| &c.handshake);
            match result {
                Ok(()) if is_joined && handshake.is_some_and(Handshake::is_complete) => {
                    return Ok(());
                }
                Ok(()) => {}
                // If the password is wrong, the access point does not say so: it stops
                // answering in the middle of the handshake, or disconnects.
                Err(cause) if handshake.is_some_and(|h| h.has_started() && !h.is_complete()) => {
                    return Err(match cause {
                        Cause::Disconnected(reason) => Cause::WrongPassword(Some(reason)),
                        Cause::NotReady => Cause::WrongPassword(None),
                        cause => cause,
                    });
                }
                Err(Cause::NotReady) if is_joined => return Err(Cause::NoKeys),
                Err(Cause::NotReady) => return Err(failure.unwrap_or(Cause::NotReady)),
                Err(cause) => return Err(cause),
            }
        }
    }

    /// Tells the firmware which security to use. The keys are agreed on by the kernel.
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
        // Optional, because not all firmwares know them: do not switch access points on
        // its own, do not negotiate the keys and do not protect management frames.
        for (name, value) in [("roam_off", 1u32), ("sup_wpa", 0), ("mfp", 0)] {
            match self.set_variable(name, &value.to_le_bytes()) {
                Ok(()) | Err(Cause::Refused(_)) => {}
                Err(cause) => return Err(cause),
            }
        }
        self.join_groups()?;
        self.set_variable("wpaie", &handshake.own_element())?;
        for (name, value) in [("auth", 0), ("wsec", ciphers), ("wpa_auth", WPA2_PASSWORD)] {
            self.set_variable(name, &value.to_le_bytes())?;
        }
        Ok(())
    }

    /// Asks for the messages sent to a group of devices that the network needs. Otherwise, the
    /// firmware discards all of them.
    fn join_groups(&mut self) -> Result<(), Cause> {
        let mut list = Vec::from(1u32.to_le_bytes()); // how many
        list.extend(net::group_mac(mdns::GROUP));
        let result = match self.set_variable("mcast_list", &list) {
            // Like Linux: if it cannot choose, all of them.
            Err(Cause::Refused(_)) => self.set_variable("allmulti", &1u32.to_le_bytes()),
            result => result,
        };
        match result {
            // Everything else works without them.
            Err(Cause::Refused(code)) => {
                warning!(
                    "wifi",
                    "the name of the board will not work: rejected ({code})"
                );
                Ok(())
            }
            result => result,
        }
    }

    fn start_join(&mut self, network: &Network) -> Result<(), Cause> {
        const DEFAULT: u32 = u32::MAX;
        // Like Linux: with the default times, the access point is often missed.
        const PROBES: u32 = 16;
        const PROBING_MS: u32 = 320;
        const LISTENING_MS: u32 = 400;
        // The country is already known: it can ask, besides listening.
        self.command(SET_PASSIVE_SCAN, true, &0u32.to_le_bytes())?;
        let mut request = Vec::new();
        request.extend((network.name.len() as u32).to_le_bytes());
        request.extend(network.name.as_bytes());
        request.resize(4 + 32, 0);
        // How to look for it: type, probes and times.
        request.extend([0xFF, 0, 0, 0]);
        for value in [PROBES, PROBING_MS, LISTENING_MS, DEFAULT] {
            request.extend(value.to_le_bytes());
        }
        request.extend(network.address);
        request.extend([0; 2]);
        match network.radio_channel {
            Some(channel) => {
                request.extend(1u32.to_le_bytes());
                request.extend(channel.to_le_bytes());
                request.extend([0; 2]);
            }
            None => request.extend([0; 4]), // on all channels
        }
        self.set_variable("join", &request)
    }

    fn close_on_error<T>(&mut self, result: Result<T, Cause>) -> Result<T, Error> {
        if result.is_err() {
            self.disconnect();
        }
        result.step("connection")
    }

    fn disconnect(&mut self) {
        const LEAVING: u32 = 3;
        let address = self.connection.take().map(|c| c.access_address);
        self.search = None;
        let mut request = Vec::from(LEAVING.to_le_bytes());
        request.extend(address.unwrap_or_default());
        request.extend([0; 2]);
        // It fails if it was not connected.
        let _ = self.command(DISCONNECT, true, &request);
    }

    fn poll_frame(&mut self, deadline: u64) -> Result<Option<Vec<u8>>, Cause> {
        while let Some(incoming) = self.poll(deadline, 5)? {
            if let Some(frame) = self.handle(incoming)? {
                return Ok(Some(frame));
            }
        }
        Ok(None)
    }

    /// Handles an event or a frame, and returns the frames that are not about the
    /// connection. Fails if it has been lost.
    fn handle(&mut self, incoming: Incoming) -> Result<Option<Vec<u8>>, Cause> {
        match incoming {
            Incoming::Event(event) => match event.kind {
                EVENT_LINK if event.flags & LINK_UP != 0 => Ok(None),
                EVENT_DEAUTHENTICATED
                | EVENT_DEAUTHENTICATED_BY_NETWORK
                | EVENT_DISASSOCIATED
                | EVENT_DISASSOCIATED_BY_NETWORK
                | EVENT_LINK => Err(Cause::Disconnected(event.reason)),
                EVENT_SCAN_RESULT => {
                    if let Some(search) = &mut self.search {
                        match event.status {
                            SCAN_PARTIAL => scan::add_results(&mut search.networks, &event.data),
                            SCAN_DONE => search.end = Some(Ok(())),
                            status => search.end = Some(Err(Cause::Refused(status as i32))),
                        }
                    }
                    Ok(None)
                }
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

    /// Handles a message of the key handshake.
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
            // The reply must go out before the keys change.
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
        // Number of the last packet: first the 32 high bits, and then the 16 low ones.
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
        /// The firmware only takes some packets at once, and may want more before the next tick:
        /// sleeping until then would leave the radio without anything to send.
        const AWAKE_MS: u64 = 20;
        const CHECK_US: u64 = 100;
        let mut body = Vec::with_capacity(4 + frame.len());
        body.extend([VERSION, 0, 0, 0]);
        body.extend(frame);

        // The firmware tells how many more packets it can take in every packet it sends.
        let start = timer::uptime_ms();
        let deadline = start + SEND_TIMEOUT_MS;
        while !(1..0x80).contains(&self.window.wrapping_sub(self.sequence)) {
            match self.receive()? {
                Some((channel, packet)) => self.keep(channel, &packet),
                None if timer::uptime_ms() > deadline => return Err(Cause::NotReady),
                None if timer::uptime_ms() < start + AWAKE_MS => timer::delay_us(CHECK_US),
                None => sched::sleep_ms(1),
            }
        }
        self.send(DATA_CHANNEL, &body)
    }

    /// Waits for an event or a frame, and fails if none arrives before time `deadline`.
    fn wait(&mut self, deadline: u64, interval_ms: u64) -> Result<Incoming, Cause> {
        self.poll(deadline, interval_ms)?.ok_or(Cause::NotReady)
    }

    /// Waits for an event or a frame until time `deadline`, checking whether there is one
    /// every `interval_ms`.
    fn poll(&mut self, deadline: u64, interval_ms: u64) -> Result<Option<Incoming>, Cause> {
        loop {
            if let Some(incoming) = self.pending.pop_front() {
                return Ok(Some(incoming));
            }
            match self.receive()? {
                Some((channel, packet)) => self.keep(channel, &packet),
                None if timer::uptime_ms() >= deadline => return Ok(None),
                None => sched::sleep_ms(interval_ms),
            }
        }
    }

    /// Keeps a packet for `wait`. If there are too many, it is lost.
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

    /// Firmware version, exactly as given: a long line of text.
    pub fn version(&mut self) -> Result<String, Error> {
        let value = self.variable("ver", 128).step("version")?;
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
            value.extend([0; 4]); // CRC, which is not used
            value.extend(part);
            self.set_variable("clmload", &value)?;
        }
        Ok(())
    }

    /// Reads `size` bytes of a firmware variable.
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

    /// Sends a command and waits for the response.
    fn command(&mut self, code: u32, is_set: bool, data: &[u8]) -> Result<Vec<u8>, Cause> {
        const SET: u16 = 1 << 1;
        self.request = self.request.wrapping_add(1);
        let mut body = Vec::with_capacity(COMMAND_HEADER + data.len());
        body.extend(code.to_le_bytes());
        body.extend((data.len() as u32).to_le_bytes());
        body.extend((if is_set { SET } else { 0 }).to_le_bytes());
        body.extend(self.request.to_le_bytes());
        body.extend([0; 4]); // result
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
                None => sched::sleep_ms(1),
            }
        }
    }

    fn send(&mut self, channel: u8, body: &[u8]) -> Result<(), Cause> {
        let size = PACKET_HEADER + body.len();
        assert!(size <= MAX_PACKET, "packet too long");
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

    /// Channel and content of the next packet, if there is one.
    fn receive(&mut self) -> Result<Option<(u8, Vec<u8>)>, Cause> {
        if !self.chip.has_packets()? {
            return Ok(None);
        }
        let mut header = [0; PACKET_HEADER];
        self.chip.read_packet(&mut header)?;
        let size = u16::from_le_bytes([header[0], header[1]]);
        let inverted = u16::from_le_bytes([header[2], header[3]]);
        if size == 0 && inverted == 0 {
            self.chip.set_empty();
            return Ok(None);
        }
        let channel = header[5] & 0xF;
        let start = header[7] as usize; // where the content starts
        let window = header[9];
        let size = size as usize;
        let is_valid = inverted == !(size as u16) && (PACKET_HEADER..=MAX_PACKET).contains(&size);
        if !is_valid {
            self.damaged += 1;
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
