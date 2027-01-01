//! What is known about the connection to the Wi-Fi network, for whoever manages the board.
//!
//! Only the task that has the chip can use it. The others leave here what they want, and find the
//! answer here too.

use crate::{
    lock::Mutex,
    scan::{Network, Security},
    timer, wifi,
};
use alloc::{string::String, vec::Vec};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// What takes the frames to the network: the Wi-Fi chip or, in the emulator, a cable.
pub trait Adapter {
    fn mac_address(&self) -> [u8; 6];
    fn send_frame(&mut self, frame: &[u8]) -> Result<(), wifi::Error>;
    /// Waits for a frame until time `deadline`. If it has already passed, it only returns one that
    /// is already there.
    fn receive_frame(&mut self, deadline: u64) -> Result<Option<Vec<u8>>, wifi::Error>;
    fn leave(&mut self);
    /// Does what has been asked for here, and leaves what it finds out.
    fn attend(&mut self, is_scan_wanted: bool, is_signal_wanted: bool);
}

#[derive(Clone)]
pub struct Link {
    pub name: String,
    pub access_point: [u8; 6],
    pub channel: u8,
    /// In dBm.
    pub signal: i16,
    pub security: Security,
    /// Whether it is the second network of the settings, because the first one has failed.
    pub is_second: bool,
    /// When it connected, in milliseconds since the board started.
    pub since: u64,
}

/// The last scan for networks.
pub struct Scan {
    pub is_running: bool,
    pub networks: Vec<Network>,
    /// When it ended, in milliseconds since the board started.
    pub ended_at: Option<u64>,
    pub error: Option<String>,
}

static LINK: Mutex<Option<Link>> = Mutex::new(None);
static MAC_ADDRESS: Mutex<Option<[u8; 6]>> = Mutex::new(None);
static SCAN: Mutex<Scan> = Mutex::new(Scan {
    is_running: false,
    networks: Vec::new(),
    ended_at: None,
    error: None,
});

static IS_SCAN_WANTED: AtomicBool = AtomicBool::new(false);
static IS_SIGNAL_WANTED: AtomicBool = AtomicBool::new(false);

pub fn connected(network: &Network, is_second: bool, mac_address: [u8; 6]) {
    MAC_ADDRESS.with(|address| *address = Some(mac_address));
    let link = Link {
        name: network.name.clone(),
        access_point: network.address,
        channel: network.channel,
        signal: network.signal,
        security: network.security,
        is_second,
        since: timer::uptime_ms(),
    };
    LINK.with(|current| *current = Some(link));
}

pub fn disconnected() {
    LINK.with(|current| *current = None);
    // Nobody is going to finish it.
    if SCAN.with(|scan| scan.is_running) {
        scanned(Err("the connection was lost".into()));
    }
}

/// The connection, if there is one. The strength of the signal is that of the last time it was
/// asked for, and this asks for it again.
pub fn current() -> Option<Link> {
    IS_SIGNAL_WANTED.store(true, Relaxed);
    LINK.with(|link| link.clone())
}

/// The one of the board.
pub fn mac_address() -> Option<[u8; 6]> {
    MAC_ADDRESS.with(|address| *address)
}

/// Asks for a scan, unless there is one already. Returns `false` if there is no connection.
pub fn ask_scan() -> bool {
    if LINK.with(|link| link.is_none()) {
        return false;
    }
    let is_new = SCAN.with(|scan| !core::mem::replace(&mut scan.is_running, true));
    if is_new {
        IS_SCAN_WANTED.store(true, Relaxed);
    }
    true
}

pub fn with_scan<R>(f: impl FnOnce(&Scan) -> R) -> R {
    SCAN.with(|scan| f(scan))
}

/// Whether somebody has asked for a scan, or for the strength of the signal, since the last time.
pub fn take_requests() -> (bool, bool) {
    let take = |flag: &AtomicBool| flag.load(Relaxed) && flag.swap(false, Relaxed);
    (take(&IS_SCAN_WANTED), take(&IS_SIGNAL_WANTED))
}

pub fn scanned(result: Result<Vec<Network>, String>) {
    SCAN.with(|scan| {
        scan.is_running = false;
        match result {
            Ok(networks) => {
                scan.networks = networks;
                scan.ended_at = Some(timer::uptime_ms());
                scan.error = None;
            }
            Err(error) => scan.error = Some(error),
        }
    });
}

pub fn set_signal(signal: i16) {
    LINK.with(|link| {
        if let Some(link) = link {
            link.signal = signal;
        }
    });
}
