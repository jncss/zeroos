//! The other end of the cable of `src/cable.rs`: a router with its servers, made up here. What the
//! board says goes through the network code of the kernel, which is also the one used at this end.
//!
//! The ports of the board can be reached through ports of this computer, and the names that the
//! board looks up lead to servers of this computer. The board cannot reach the real network.

use crate::{
    dhcp, mdns,
    net::{Config, Host},
};
use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const ROUTER: Ipv4Addr = Ipv4Addr::new(192, 168, 77, 1);
/// The one given to the board.
pub const BOARD: Ipv4Addr = Ipv4Addr::new(192, 168, 77, 50);
const ROUTER_MAC: [u8; 6] = [2, 0, 0, 0, 0, 1];

const DNS_PORT: u16 = 53;
const NTP_PORT: u16 = 123;
/// From 1900 to 1970, in seconds.
const FROM_1900: u64 = 2_208_988_800;

/// How often the connections are looked at.
const TICK: Duration = Duration::from_millis(1);
const MAX_FRAME: usize = 2048;

pub struct Router {
    /// Where QEMU has to connect the cable.
    pub port: u16,
    /// Ports of this computer that lead to those of the board.
    entries: HashMap<u16, u16>,
    /// While it is set, those who connect do not take anything of what the board sends.
    pub are_deaf: Arc<AtomicBool>,
    /// MAC addresses of the computers that the board has tried to turn on.
    pub woken: Arc<Mutex<Vec<[u8; 6]>>>,
}

/// A connection of this computer joined to one of the board.
struct Bridge {
    /// How the host calls the one of the board.
    id: u64,
    stream: TcpStream,
    /// From the board, for this computer.
    taken: Vec<u8>,
    is_deaf: bool,
    /// Whether this computer has been told that the board will not send anything else.
    is_told: bool,
}

impl Router {
    /// `ports`: those of the board that can be reached. `servers`: ports that the board can reach,
    /// with the port of this computer that answers, whatever the name is.
    pub fn start(ports: &[u16], servers: &[(u16, u16)]) -> Self {
        let cable = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = cable.local_addr().unwrap().port();
        let listeners: Vec<(u16, TcpListener)> = ports
            .iter()
            .map(|&port| {
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                listener.set_nonblocking(true).unwrap();
                (port, listener)
            })
            .collect();
        let entries = listeners
            .iter()
            .map(|(port, listener)| (*port, listener.local_addr().unwrap().port()))
            .collect();
        let servers = servers.to_vec();
        let are_deaf = Arc::new(AtomicBool::new(false));
        let deaf = are_deaf.clone();
        let woken = Arc::new(Mutex::new(Vec::new()));
        let heard = woken.clone();
        thread::spawn(move || {
            cable.set_nonblocking(true).unwrap();
            loop {
                match cable.accept() {
                    // Each time that the board starts, the cable is another one.
                    Ok((cable, _)) => serve(cable, &listeners, &servers, &deaf, &heard),
                    // Nobody answers for a board that is off.
                    Err(_) => listeners.iter().for_each(|(_, listener)| {
                        let _ = listener.accept();
                    }),
                }
                thread::sleep(TICK);
            }
        });
        Self {
            port,
            entries,
            are_deaf,
            woken,
        }
    }

    /// Address in this computer of a port of the board.
    pub fn address(&self, port: u16) -> String {
        format!("127.0.0.1:{}", self.entries[&port])
    }
}

/// Until the board is turned off.
fn serve(
    cable: TcpStream,
    listeners: &[(u16, TcpListener)],
    servers: &[(u16, u16)],
    are_deaf: &AtomicBool,
    woken: &Mutex<Vec<[u8; 6]>>,
) {
    cable.set_nonblocking(false).unwrap();
    cable.set_nodelay(true).unwrap();
    let frames = read_frames(cable.try_clone().unwrap());
    let mut cable = cable;
    let config = Config {
        address: ROUTER,
        prefix: 24,
        gateway: None,
        name_server: None,
    };
    let name = "router".into();
    let mut host = Host::new(ROUTER_MAC, name, Some(config), "0.0.0.0".into(), random);
    // It was there long before the board: it does not have to check its address now.
    let mut before = 0;
    while host.address().is_none() {
        before += 1_000;
        host.poll(before);
    }
    while host.next_outgoing().is_some() {}
    let start = Instant::now();
    for &(port, _) in servers {
        host.listen(port.into(), port);
    }
    // After the listeners, which are called as their ports.
    let mut next_id = 1 << 16;
    let mut bridges: Vec<Bridge> = Vec::new();
    loop {
        let wait = frames.recv_timeout(TICK);
        let now = before + start.elapsed().as_millis() as u64;
        let mut next = match wait {
            Ok(frame) => Some(frame),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        while let Some(frame) = next {
            woken.lock().unwrap().extend(woken_by(&frame));
            match answer(&frame) {
                Some(answer) => {
                    if send(&mut cable, &answer).is_err() {
                        return;
                    }
                }
                None => host.receive(&frame, now),
            }
            next = frames.try_recv().ok();
        }

        for (port, listener) in listeners {
            while let Ok((stream, _)) = listener.accept() {
                next_id += 1;
                if host.open(next_id, (BOARD, *port)).is_ok() {
                    let mut bridge = Bridge::new(next_id, stream);
                    bridge.is_deaf = are_deaf.load(Relaxed);
                    bridges.push(bridge);
                }
            }
        }
        for &(port, local) in servers {
            while host.take(port.into(), next_id + 1) {
                next_id += 1;
                match TcpStream::connect(("127.0.0.1", local)) {
                    Ok(stream) => bridges.push(Bridge::new(next_id, stream)),
                    Err(_) => host.release(next_id),
                }
            }
        }
        bridges.retain_mut(|bridge| {
            let is_alive = bridge.carry(&mut host);
            if !is_alive {
                host.release(bridge.id);
            }
            is_alive
        });

        host.poll(now);
        while host.next_notice().is_some() {}
        while let Some(frame) = host.next_outgoing() {
            if send(&mut cable, &frame).is_err() {
                return;
            }
        }
    }
}

impl Bridge {
    fn new(id: u64, stream: TcpStream) -> Self {
        stream.set_nonblocking(true).unwrap();
        stream.set_nodelay(true).unwrap();
        Self {
            id,
            stream,
            taken: Vec::new(),
            is_deaf: false,
            is_told: false,
        }
    }

    /// Takes to each end what the other one has sent. Returns `false` once it is over.
    fn carry(&mut self, host: &mut Host) -> bool {
        let Some(connection) = host.owned(self.id) else {
            return false;
        };
        if connection.is_requesting() {
            return true;
        }
        while !self.is_deaf && connection.received() + self.taken.len() > 0 {
            if self.taken.is_empty() {
                self.taken = connection.read(16 << 10);
            }
            match self.stream.write(&self.taken) {
                Ok(count) => drop(self.taken.drain(..count)),
                Err(error) if error.kind() == ErrorKind::WouldBlock => return true,
                Err(_) => return false,
            }
        }
        if connection.is_over() {
            return false;
        }
        if connection.is_finished() && !self.is_told {
            self.is_told = true;
            let _ = self.stream.shutdown(Shutdown::Write);
        }
        let mut buffer = [0; 16 << 10];
        while connection.is_open() && connection.room() > 0 {
            let room = connection.room().min(buffer.len());
            match self.stream.read(&mut buffer[..room]) {
                Ok(0) => connection.close(),
                Ok(count) => connection.write(&buffer[..count]),
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(_) => return false,
            }
        }
        true
    }
}

fn random() -> u64 {
    RandomState::new().hash_one(0)
}

/// Before each frame, its size goes in 4 bytes.
fn read_frames(mut cable: TcpStream) -> Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        loop {
            let mut size = [0; 4];
            if cable.read_exact(&mut size).is_err() {
                return;
            }
            let size = u32::from_be_bytes(size) as usize;
            assert!(size <= MAX_FRAME, "the board has sent {size} bytes at once");
            let mut frame = vec![0; size];
            if cable.read_exact(&mut frame).is_err() || sender.send(frame).is_err() {
                return;
            }
        }
    });
    receiver
}

fn send(cable: &mut TcpStream, frame: &[u8]) -> std::io::Result<()> {
    let size = (frame.len() as u32).to_be_bytes();
    cable.write_all(&[&size, frame].concat())
}

/// The computer that a frame for everyone turns on, if it is for that.
fn woken_by(frame: &[u8]) -> Option<[u8; 6]> {
    let content = frame.get(42..).filter(|_| frame[..6] == [0xFF; 6])?;
    let mac = content.strip_prefix(&[0xFF; 6])?.first_chunk::<6>()?;
    (content[6..] == mac.repeat(16)).then_some(*mac)
}

/// What the servers of the router say to a frame, if it is for them.
fn answer(frame: &[u8]) -> Option<Vec<u8>> {
    const UDP: u8 = 17;
    let (header, packet) = frame.split_at_checked(14)?;
    if let Some(answer) = ping(header, packet) {
        return Some([&frame[6..12], &ROUTER_MAC, &[8, 0], &answer].concat());
    }
    if header[12..] != [8, 0] || packet.len() < 28 || packet[0] != 0x45 || packet[9] != UDP {
        return None;
    }
    let number = |place| u16::from_be_bytes([packet[place], packet[place + 1]]);
    let (from, to) = (number(20), number(22));
    let content = packet.get(28..usize::from(number(2)))?;
    let (destination, answer) = match to {
        dhcp::SERVER_PORT => (Ipv4Addr::BROADCAST, lease(content)?),
        DNS_PORT => (BOARD, name(content)?),
        NTP_PORT => (BOARD, time(content)?),
        mdns::PORT => (mdns::GROUP, services(content)?),
        _ => return None,
    };
    let mut packet = vec![0x45, 0];
    packet.extend((28 + answer.len() as u16).to_be_bytes());
    packet.extend([0, 0, 0, 0, 64, UDP, 0, 0]);
    packet.extend(ROUTER.octets());
    packet.extend(destination.octets());
    let sum = checksum(&packet);
    packet[10..12].copy_from_slice(&sum);
    packet.extend(to.to_be_bytes());
    packet.extend(from.to_be_bytes());
    packet.extend((8 + answer.len() as u16).to_be_bytes());
    // Without a checksum, which is optional.
    packet.extend([0, 0]);
    packet.extend(answer);
    Some([&frame[6..12], &ROUTER_MAC, &[8, 0], &packet].concat())
}

fn checksum(data: &[u8]) -> [u8; 2] {
    let pairs = data.chunks(2);
    let sum = pairs.map(|pair| u32::from(pair[0]) << 8 | pair.get(1).map_or(0, |&b| b.into()));
    let sum = sum.fold(0, |sum: u32, pair| (sum + pair) % 0xFFFF);
    (!(sum as u16)).to_be_bytes()
}

/// For a ping to the internet: everything there is behind this router and another one, and answers, but
/// for `NOWHERE`.
fn ping(header: &[u8], packet: &[u8]) -> Option<Vec<u8>> {
    const ICMP: u8 = 1;
    const SECOND: [u8; 4] = [10, 0, 0, 1];
    const NOWHERE: [u8; 4] = [203, 0, 113, 1];
    if header[12..] != [8, 0] || packet.len() < 28 || packet[0] != 0x45 || packet[9] != ICMP {
        return None;
    }
    let destination: [u8; 4] = packet[16..20].try_into().unwrap();
    if destination[..3] == ROUTER.octets()[..3] || packet[20] != 8 {
        return None;
    }
    let size = usize::from(u16::from_be_bytes([packet[2], packet[3]]));
    let quote = || packet[..28].to_vec();
    let (source, kind, rest) = match packet[8] {
        1 => (ROUTER.octets(), [11, 0], [vec![0; 4], quote()].concat()),
        2 => (SECOND, [11, 0], [vec![0; 4], quote()].concat()),
        _ if destination == NOWHERE => (SECOND, [3, 1], [vec![0; 4], quote()].concat()),
        _ => (destination, [0, 0], packet[24..size].to_vec()),
    };
    let mut message = [&kind[..], &[0, 0], &rest].concat();
    let sum = checksum(&message);
    message[2..4].copy_from_slice(&sum);
    let mut answer = vec![0x45, 0];
    answer.extend((20 + message.len() as u16).to_be_bytes());
    answer.extend([0, 0, 0, 0, 62, ICMP, 0, 0]);
    answer.extend(source);
    answer.extend(BOARD.octets());
    let sum = checksum(&answer);
    answer[10..12].copy_from_slice(&sum);
    answer.extend(message);
    Some(answer)
}

/// DHCP: always the same address, for an hour.
fn lease(request: &[u8]) -> Option<Vec<u8>> {
    const KIND: u8 = 53;
    let mut options = request.get(240..)?;
    let kind = loop {
        match options {
            [KIND, 1, kind, ..] => break *kind,
            [_, size, rest @ ..] => options = rest.get(usize::from(*size)..)?,
            _ => return None,
        }
    };
    let (router, board) = (ROUTER.octets(), BOARD.octets());
    let mut answer = vec![0; 240];
    answer[..4].copy_from_slice(&[2, 1, 6, 0]);
    answer[4..8].copy_from_slice(&request[4..8]);
    answer[16..20].copy_from_slice(&board);
    answer[28..34].copy_from_slice(&request[28..34]);
    answer[236..].copy_from_slice(&[99, 130, 83, 99]);
    // Offered, or accepted.
    answer.extend([KIND, 1, if kind == 1 { 2 } else { 5 }]);
    answer.extend([51, 4, 0, 0, 0x0E, 0x10, 1, 4, 255, 255, 255, 0]);
    for option in [54, 3, 6] {
        answer.extend([option, 4]);
        answer.extend(router);
    }
    answer.push(255);
    Some(answer)
}

/// DNS: every name is the router, except `missing.test`, and so is the name of every address.
fn name(question: &[u8]) -> Option<Vec<u8>> {
    const MISSING: &[u8] = b"\x07missing\x04test\0";
    let mut end = 12;
    while question.get(end)? != &0 {
        end += 1 + usize::from(question[end]);
    }
    // Without what may come after the question.
    let mut answer = question.get(..end + 5)?.to_vec();
    let is_missing = &answer[12..=end] == MISSING;
    let content: &[u8] = match answer[end + 2] {
        _ if is_missing => &[],
        1 => &ROUTER.octets(),
        12 => b"\x06router\x04home\0",
        // The name is that of the question, after "mail".
        15 => b"\0\x0A\x04mail\xC0\x0C",
        16 => b"\x05hello\x06 world",
        _ => &[],
    };
    let count = u8::from(!content.is_empty());
    let code = if is_missing { 0x83 } else { 0x80 };
    answer[2..12].copy_from_slice(&[0x81, code, 0, 1, 0, count, 0, 0, 0, 0]);
    if count > 0 {
        let kind = answer[end + 2];
        answer.extend([0xC0, 12, 0, kind, 0, 1, 0, 0, 0, 60, 0, content.len() as u8]);
        answer.extend(content);
    }
    Some(answer)
}

/// What a printer and a web page say about themselves. The printer only answers to what it is asked for, and
/// its kind is not one of the usual ones.
fn services(message: &[u8]) -> Option<Vec<u8>> {
    let name = |labels: &[&str]| {
        let labels = labels.iter();
        let parts = labels.map(|label| [&[label.len() as u8], label.as_bytes()].concat());
        [parts.collect::<Vec<_>>().concat(), vec![0]].concat()
    };
    let all = name(&["_services", "_dns-sd", "_udp", "local"]);
    let (pages, inks) = (name(&["_http", "_tcp", "local"]), name(&["_ink", "_tcp", "local"]));
    let page = name(&["Settings", "_http", "_tcp", "local"]);
    let printer = name(&["Office, 2nd. floor", "_ink", "_tcp", "local"]);
    let hosts = [name(&["web", "local"]), name(&["printer", "local"])];
    let place = |port: u16, host: &[u8]| [&[0; 4][..], &port.to_be_bytes(), host].concat();
    let text = |line: &str| [&[line.len() as u8], line.as_bytes()].concat();
    // What is asked for, and what the answer has: name, kind and content.
    let (pointer, place_kind, text_kind, address) = (12, 33, 16, 1);
    let known = [
        (&all, pointer, vec![(&all, pointer, inks.clone())]),
        (&inks, pointer, vec![(&inks, pointer, printer.clone())]),
        (&printer, place_kind, vec![(&printer, place_kind, place(631, &hosts[1]))]),
        (&printer, text_kind, vec![(&printer, text_kind, text("ty=Inkwell 3000"))]),
        (&hosts[1], address, vec![(&hosts[1], address, vec![192, 168, 77, 31])]),
        (
            &pages,
            pointer,
            vec![
                (&pages, pointer, page.clone()),
                (&page, place_kind, place(8000, &hosts[0])),
                (&page, text_kind, text("path=/start page")),
                (&hosts[0], address, vec![192, 168, 77, 30]),
            ],
        ),
    ];
    let mut answer = vec![0, 0, 0x84, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    for (asked, kind, records) in known {
        let question = [&asked[..], &[0, kind]].concat();
        if !message.windows(question.len()).any(|part| part == question) {
            continue;
        }
        for (name, kind, content) in records {
            answer[7] += 1;
            answer.extend([&name[..], &[0, kind, 0, 1, 0, 0, 0, 120]].concat());
            answer.extend((content.len() as u16).to_be_bytes());
            answer.extend(content);
        }
    }
    (answer[7] > 0).then_some(answer)
}

/// NTP: the time of this computer.
fn time(request: &[u8]) -> Option<Vec<u8>> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let seconds = (now.as_secs() + FROM_1900) as u32;
    let fraction = ((u64::from(now.subsec_nanos()) << 32) / 1_000_000_000) as u32;
    let mut answer = vec![0; 48];
    answer[..4].copy_from_slice(&[0x24, 2, 6, 0xEC]);
    answer[12..16].copy_from_slice(&[127, 0, 0, 1]);
    answer[24..32].copy_from_slice(request.get(40..48)?);
    for place in [16, 32, 40] {
        answer[place..place + 4].copy_from_slice(&seconds.to_be_bytes());
        answer[place + 4..place + 8].copy_from_slice(&fraction.to_be_bytes());
    }
    Some(answer)
}
