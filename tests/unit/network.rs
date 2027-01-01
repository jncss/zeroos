//! Network: two boards on a cable that loses, repeats, changes and delays what goes through it, and
//! the servers of the router.

use crate::{
    Random, dhcp,
    dns::{self, Lookup},
    mdns,
    net::{Config, Host, Notice, Reply, ethernet},
    ntp,
    probe::{MAX_SIZE, Outcome, Sweep},
    services::{Browser, Service},
};
use std::{cell::RefCell, net::Ipv4Addr};

const WEB: u16 = 80;
/// Names of the listener and of each end of the connection.
const LISTENER: u64 = 100;
const SERVER: u64 = 101;
const CLIENT: u64 = 102;

fn random() -> u64 {
    thread_local!(static NUMBERS: RefCell<Random> = RefCell::new(Random::new(7)));
    NUMBERS.with(|numbers| numbers.borrow_mut().next())
}

fn address(last: u8) -> Ipv4Addr {
    Ipv4Addr::new(192, 168, 1, last)
}

fn board(number: u8, last: u8, name: &str) -> Host {
    let config = Config {
        address: address(last),
        prefix: 24,
        gateway: None,
        name_server: None,
    };
    let mac = [2, 0, 0, 0, 0, number];
    Host::new(mac, name.into(), Some(config), "192.168.1.1".into(), random)
}

struct Cable {
    boards: [Host; 2],
    notices: [Vec<Notice>; 2],
    now: u64,
    /// Frames on their way: when they arrive, where and what.
    frames: Vec<(u64, usize, Vec<u8>)>,
    /// How many of each 100 are lost, and the same for those that are repeated or changed.
    losses: usize,
    random: Random,
}

impl Cable {
    fn new(boards: [Host; 2], losses: usize) -> Self {
        Self {
            boards,
            notices: [vec![], vec![]],
            now: 0,
            frames: vec![],
            losses,
            random: Random::new(8 + losses as u64),
        }
    }

    /// Until the next thing that has to happen.
    fn step(&mut self) {
        for index in 0..2 {
            self.boards[index].poll(self.now);
            while let Some(mut frame) = self.boards[index].next_outgoing() {
                let mut is_unlucky = || self.random.below(100) < self.losses;
                let (is_lost, is_repeated, is_changed) = (is_unlucky(), is_unlucky(), is_unlucky());
                if is_lost {
                    continue;
                }
                let mut wait = || 1 + self.random.below(20) as u64;
                let waits = [wait(), wait()];
                if is_repeated {
                    self.frames
                        .push((self.now + waits[1], 1 - index, frame.clone()));
                }
                // After the Ethernet and IP headers: nothing else would find out about those.
                if is_changed && frame.len() > 34 {
                    let place = 34 + self.random.below(frame.len() - 34);
                    frame[place] ^= 1 << self.random.below(8);
                }
                self.frames.push((self.now + waits[0], 1 - index, frame));
            }
            self.notices[index].extend(std::iter::from_fn(|| self.boards[index].next_notice()));
        }
        let next = self.frames.iter().map(|&(time, ..)| time).min();
        let deadlines = self.boards.iter().map(Host::deadline);
        // What the test itself does also has its times.
        let next = deadlines.chain(next).min().unwrap().min(self.now + 1_000);
        self.now = next.max(self.now + 1);
        let (due, waiting) = std::mem::take(&mut self.frames)
            .into_iter()
            .partition(|&(time, ..)| time <= self.now);
        self.frames = waiting;
        let due: Vec<(u64, usize, Vec<u8>)> = due;
        for (_, index, frame) in due {
            self.boards[index].receive(&frame, self.now);
        }
    }

    /// Returns whether it happens before `limit`, in milliseconds.
    fn wait(&mut self, limit: u64, mut is_done: impl FnMut(&mut Self) -> bool) -> bool {
        let end = self.now + limit;
        while self.now < end {
            if is_done(self) {
                return true;
            }
            self.step();
        }
        false
    }

    fn connect(&mut self) {
        let has_addresses = |cable: &mut Self| {
            let mut boards = cable.boards.iter();
            boards.all(|board| board.address().is_some())
        };
        assert!(self.wait(30_000, has_addresses));
        self.boards[1].listen(LISTENER, WEB);
        self.boards[0].open(CLIENT, (address(2), WEB)).unwrap();
        assert!(self.wait(60_000, |cable| cable.boards[1].take(LISTENER, SERVER)));
    }
}

/// Sends something both ways at once, and closes the connection.
/// `pause`: how long each board goes without reading, every now and then.
fn exchange(losses: usize, seed: u64, size: usize, pause: u64) {
    let mut cable = Cable::new([board(1, 1, "one"), board(2, 2, "two")], losses);
    cable.random = Random::new(1 + seed);
    cable.connect();
    let ids = [CLIENT, SERVER];
    let sent = [cable.random.bytes(size), cable.random.bytes(size / 2)];
    let (mut written, mut received) = ([0; 2], [vec![], vec![]]);
    let mut reads_at = [0; 2];
    let is_done = cable.wait(3_600_000, |cable| {
        let mut is_done = true;
        let now = cable.now;
        for index in 0..2 {
            let connection = cable.boards[index]
                .owned(ids[index])
                .expect("connection lost");
            let rest = &sent[index][written[index]..];
            let room = connection.room().min(rest.len());
            connection.write(&rest[..room]);
            written[index] += room;
            if now >= reads_at[index] {
                let size = 1 + random() as usize % 9_000;
                received[index].extend(connection.read(size));
                if pause > 0 && connection.received() == 0 {
                    reads_at[index] = now + pause;
                }
            }
            // From then on, whatever arrives is discarded.
            let has_everything = received[index].len() >= sent[1 - index].len();
            if room == rest.len() && has_everything {
                connection.close();
            }
            is_done &= has_everything;
        }
        is_done
    });
    let sizes = [&sent, &received].map(|data| data.each_ref().map(Vec::len));
    assert!(is_done, "{losses}% lost, seed {seed}: {sizes:?}");
    assert!(received[0] == sent[1] && received[1] == sent[0]);
    // Nothing is left behind.
    cable.boards[0].release(CLIENT);
    cable.boards[1].release(SERVER);
    let is_over = |cable: &mut Cable| {
        cable.boards[0].owned(CLIENT).is_none() && cable.boards[1].owned(SERVER).is_none()
    };
    assert!(cable.wait(600_000, is_over));
}

#[test]
fn connections_carry_everything_in_order() {
    exchange(0, 0, 1_000_000, 0);
    exchange(0, 0, 0, 0);
    // The window fills up.
    exchange(0, 0, 1_000_000, 3_000);
}

#[test]
fn connections_stand_a_bad_network() {
    // With more losses than this, some connection is given up on, as it should.
    for losses in [1, 2, 4] {
        for seed in 0..20 {
            exchange(losses, seed, 200_000, 0);
            exchange(losses, seed, 200_000, 3_000);
        }
    }
}

/// Addresses of the network card of the board, and of that of whoever sends.
const BOARD: [u8; 6] = [2, 0, 0, 0, 0, 1];
const OWN: [u8; 6] = [2, 0, 0, 0, 0, 9];

/// The other end of a connection with a board, without limits of its own.
struct Sender {
    board: Host,
    now: u64,
    port: u16,
    /// Of what it sends, and of what it has received.
    sequence: u32,
    acknowledged: u32,
    /// What its windows, and those of the board, are divided by.
    has_scale: bool,
    scale: u8,
    /// Up to where it can send.
    limit: u32,
    answers: usize,
    /// Where the content sent by the board starts, and its size.
    arrived: Vec<(u32, usize)>,
}

impl Sender {
    const SYNCHRONIZE: u8 = 1 << 1;
    const ACKNOWLEDGE: u8 = 1 << 4;

    fn new() -> Self {
        let mut board = board(1, 1, "one");
        board.listen(LISTENER, WEB);
        let mut sender = Self {
            board,
            now: 0,
            port: 5_000,
            sequence: 0,
            acknowledged: 0,
            has_scale: false,
            scale: 0,
            limit: 0,
            answers: 0,
            arrived: vec![],
        };
        while sender.board.address().is_none() {
            sender.now += 1_000;
            sender.listen();
        }
        sender
    }

    /// Opens another connection, and leaves the one there was.
    fn connect(&mut self, id: u64, has_scale: bool) {
        self.port += 1;
        (self.sequence, self.has_scale, self.scale) = (u32::MAX - 100_000, has_scale, 0);
        let options: &[u8] = match has_scale {
            true => &[1, 3, 3, 7, 2, 4, 5, 0xB4],
            false => &[2, 4, 5, 0xB4],
        };
        self.send_segment(self.sequence, Self::SYNCHRONIZE, options, &[]);
        self.sequence += 1;
        self.listen();
        self.send_segment(self.sequence, Self::ACKNOWLEDGE, &[], &[]);
        assert!(self.board.take(LISTENER, id));
    }

    fn send_segment(&mut self, sequence: u32, flags: u8, options: &[u8], content: &[u8]) {
        let [from, to] = [address(9), address(1)];
        let mut segment = [self.port, WEB].map(u16::to_be_bytes).concat();
        segment.extend([sequence, self.acknowledged].map(u32::to_be_bytes).concat());
        segment.extend([((20 + options.len()) as u8 / 4) << 4, flags, 0xFF, 0xFF]);
        segment.extend([0; 4]);
        segment.extend(options);
        segment.extend(content);
        let size = (segment.len() as u16).to_be_bytes();
        let start = [&from.octets()[..], &to.octets(), &[0, 6], &size].concat();
        let sum = checksum(&[&start[..], &segment].concat());
        segment[16..18].copy_from_slice(&sum.to_be_bytes());

        let size = (20 + segment.len() as u16).to_be_bytes();
        let mut packet = vec![0x45, 0, size[0], size[1], 0, 0, 0, 0, 64, 6, 0, 0];
        packet.extend([from.octets(), to.octets()].concat());
        let sum = checksum(&packet);
        packet[10..12].copy_from_slice(&sum.to_be_bytes());
        packet.extend(segment);
        let frame = ethernet(BOARD, OWN, [8, 0], &packet);
        self.board.receive(&frame, self.now);
    }

    /// Sends everything that the board says that it can take, up to `size` bytes.
    fn send(&mut self, size: usize) -> usize {
        let mut sent = 0;
        self.listen();
        while sent < size && self.room() > 0 {
            let bytes = (0..1_460).map(|n| self.sequence.wrapping_add(n) as u8);
            let content: Vec<u8> = bytes.collect();
            let count = content.len().min(size - sent).min(self.room());
            self.send_segment(self.sequence, Self::ACKNOWLEDGE, &[], &content[..count]);
            self.sequence = self.sequence.wrapping_add(count as u32);
            sent += count;
        }
        self.listen();
        sent
    }

    fn room(&self) -> usize {
        self.limit.wrapping_sub(self.sequence) as usize
    }

    /// Attends to what the board says.
    fn listen(&mut self) {
        self.board.poll(self.now);
        while let Some(frame) = self.board.next_outgoing() {
            if frame[12..14] == [8, 6] && frame[38..42] == address(9).octets() {
                // The board asks who has this address.
                let mut answer = frame[14..22].to_vec();
                answer[7] = 2;
                answer.extend(OWN);
                answer.extend([&address(9).octets()[..], &frame[22..32]].concat());
                let frame = ethernet(BOARD, OWN, [8, 6], &answer);
                self.board.receive(&frame, self.now);
                continue;
            }
            let is_mine = frame[12..14] == [8, 0]
                && frame[23] == 6
                && frame[36..38] == self.port.to_be_bytes();
            if !is_mine {
                continue;
            }
            let segment = &frame[34..];
            let number = |at: usize| u32::from_be_bytes(segment[at..at + 4].try_into().unwrap());
            let window = u32::from(u16::from_be_bytes([segment[14], segment[15]]));
            if segment[13] & Self::SYNCHRONIZE != 0 {
                self.acknowledged = number(4).wrapping_add(1);
                let options = &segment[20..usize::from(segment[12] >> 4) * 4];
                let place = options.windows(2).position(|pair| pair == [3, 3]);
                assert_eq!(place.is_some(), self.has_scale);
                self.scale = place.map_or(0, |place| options[place + 2]);
                self.limit = number(8).wrapping_add(window);
            } else {
                self.limit = number(8).wrapping_add(window << self.scale);
            }
            self.answers += 1;
            // Short frames could have something after the packet.
            let end = usize::from(u16::from_be_bytes([frame[16], frame[17]])) + 14;
            let size = end - 34 - usize::from(segment[12] >> 4) * 4;
            if size > 0 {
                self.arrived.push((number(4), size));
            }
        }
    }

    /// Tells the board that everything before `number` has arrived. Returns what it sends then.
    fn acknowledge(&mut self, number: u32) -> Vec<(u32, usize)> {
        self.acknowledged = number;
        self.send_segment(self.sequence, Self::ACKNOWLEDGE, &[], &[]);
        self.listen();
        std::mem::take(&mut self.arrived)
    }

    /// Reads what has been received by one of the connections.
    fn read(&mut self, id: u64, size: usize) -> Vec<u8> {
        self.board.owned(id).unwrap().read(size)
    }
}

fn checksum(data: &[u8]) -> u16 {
    let pairs = data.chunks(2);
    let sum = pairs.map(|pair| u32::from(pair[0]) << 8 | pair.get(1).map_or(0, |&b| b.into()));
    let sum = sum.fold(0, |sum: u32, pair| (sum + pair) % 0xFFFF);
    !(sum as u16)
}

#[test]
fn what_is_read_fast_can_have_more_waiting() {
    const INITIAL: usize = 0xFFFF;
    const MOST: usize = 1 << 20;
    let mut sender = Sender::new();
    for (id, has_scale, wait, expected) in [
        (1, true, 10, MOST),
        (2, false, 10, INITIAL),
        // It reads slowly, so there is no need.
        (3, true, 2_000, INITIAL),
    ] {
        sender.connect(id, has_scale);
        let mut next = sender.sequence;
        for _ in 0..40 {
            sender.send(MOST);
            sender.now += wait;
            while let data = sender.read(id, 40_000)
                && !data.is_empty()
            {
                for byte in data {
                    assert_eq!(byte, next as u8);
                    next = next.wrapping_add(1);
                }
            }
        }
        sender.send(0);
        // Nobody reads now: all of it has to wait there.
        let size = sender.send(10 * MOST);
        let waiting = sender.board.owned(id).unwrap().received();
        assert_eq!(size, waiting, "{id}");
        assert!((expected - 31..=expected).contains(&size), "{id}: {size}");
        assert_eq!(sender.send(1), 0);
        // As soon as there is a lot of room, it is told, even if nothing arrives.
        sender.read(id, size * 3 / 4);
        sender.listen();
        assert!(sender.room() > size / 2, "{id}: {}", sender.room());
    }
}

#[test]
fn many_fast_connections_do_not_take_all_the_memory() {
    let mut sender = Sender::new();
    let mut total = 0;
    for id in 0..40 {
        sender.connect(id, true);
        for _ in 0..10 {
            sender.send(1 << 20);
            sender.read(id, 1 << 20);
        }
        total += sender.send(2 << 20);
        // It is the turn of the others to read, and none of them does.
        assert!(total <= (16 << 20) + 40 * 0xFFFF, "{id}: {total}");
    }
    assert!(total > 16 << 20);
    // What one leaves is for the next one.
    for id in 0..40 {
        sender.board.release(id);
    }
    sender.connect(50, true);
    for _ in 0..10 {
        sender.send(1 << 20);
        sender.read(50, 1 << 20);
    }
    assert!(sender.send(2 << 20) > 1_000_000);
}

#[test]
fn what_is_missing_is_told_for_each_segment_after_it() {
    let mut sender = Sender::new();
    sender.connect(1, true);
    let content = |start: u32| -> Vec<u8> { (start..).take(1_000).map(|n| n as u8).collect() };
    let first = sender.sequence;
    let send = |sender: &mut Sender, number: u32| {
        let start = first.wrapping_add(number * 1_000);
        sender.send_segment(start, Sender::ACKNOWLEDGE, &[], &content(start));
    };
    sender.answers = 0;
    // All of them arrive before the board can answer.
    for number in 0..8 {
        send(&mut sender, number);
    }
    sender.listen();
    assert_eq!(sender.answers, 1);
    for number in [9, 10, 11, 12] {
        send(&mut sender, number);
    }
    sender.listen();
    assert_eq!(sender.answers, 5);
    assert_eq!(sender.read(1, 100_000).len(), 8_000);
    for number in [13, 14, 8] {
        send(&mut sender, number);
    }
    sender.listen();
    // Otherwise, it would seem that the next one was lost too.
    assert_eq!(sender.answers, 6);
    let data = sender.read(1, 100_000);
    let expected: Vec<u8> = (8..15)
        .flat_map(|n| content(first.wrapping_add(n * 1_000)))
        .collect();
    assert!(data == expected);
}

#[test]
fn more_is_sent_at_once_as_it_arrives() {
    let mut sender = Sender::new();
    sender.connect(1, true);
    sender.arrived.clear();
    let first = sender.acknowledged;
    let connection = sender.board.owned(1).unwrap();
    connection.write(&vec![7; connection.room()]);
    sender.listen();
    let sent = std::mem::take(&mut sender.arrived);
    assert_eq!(sent.len(), 10);
    // A single acknowledgment for all of them is as good as one for each.
    assert_eq!(sender.acknowledge(first + 10 * 1_460).len(), 20);
    assert_eq!(sender.acknowledge(first + 30 * 1_460).len(), 40);
}

#[test]
fn several_losses_are_repaired_without_waiting() {
    let mut sender = Sender::new();
    sender.connect(1, true);
    sender.arrived.clear();
    let first = sender.acknowledged;
    let size = 30 * 1_460;
    sender.board.owned(1).unwrap().write(&vec![7; size]);
    sender.listen();
    sender.arrived.clear();
    let mut sent = sender.acknowledge(first + 10 * 1_460);
    sent.retain(|(start, _)| ![10, 14, 15, 29].map(|n| first + n * 1_460).contains(start));
    assert_eq!(sent.len(), 16);
    let mut has_arrived = vec![false; 30];
    has_arrived[..10].fill(true);
    let mut repeated = 0;
    // The time does not go by.
    for (start, _) in sent.into_iter().chain([(first, 0); 200]) {
        has_arrived[(start - first) as usize / 1_460] = true;
        let whole = has_arrived.iter().take_while(|&&arrived| arrived).count();
        for (start, _) in sender.acknowledge(first + whole as u32 * 1_460) {
            has_arrived[(start - first) as usize / 1_460] = true;
            repeated += 1;
        }
    }
    assert!(has_arrived.iter().all(|&arrived| arrived));
    assert!(repeated < 40, "{repeated}");
    assert_eq!(sender.board.connections().next().unwrap().outgoing, 0);
}

#[test]
fn connections_stand_some_time_without_network() {
    let mut cable = Cable::new([board(1, 1, "one"), board(2, 2, "two")], 0);
    cable.connect();
    let received = |cable: &mut Cable| cable.boards[1].owned(SERVER).unwrap().received();
    // After this, it is known that the acknowledgments do not take long.
    for _ in 0..20 {
        let before = received(&mut cable);
        cable.boards[0].owned(CLIENT).unwrap().write(b"something");
        assert!(cable.wait(5_000, |cable| received(cable) == before + 9));
    }
    cable.wait(1_000, |_| false);
    cable.losses = 100;
    let before = received(&mut cable);
    cable.boards[0].owned(CLIENT).unwrap().write(b"and more");
    cable.wait(35_000, |_| false);
    cable.losses = 0;
    assert!(cable.wait(40_000, |cable| received(cable) == before + 8));
}

#[test]
fn closed_ports_refuse_and_nobody_is_waited_for_forever() {
    let mut cable = Cable::new([board(1, 1, "one"), board(2, 2, "two")], 0);
    cable.connect();
    cable.boards[0].open(1, (address(2), 81)).unwrap();
    let is_refused = |cable: &mut Cable| {
        let connection = cable.boards[0].owned(1);
        connection.is_some_and(|connection| connection.was_refused())
    };
    assert!(cable.wait(5_000, is_refused));
    // The other end disappears with something on its way.
    cable.losses = 100;
    cable.boards[0]
        .owned(CLIENT)
        .unwrap()
        .write(b"is anybody there?");
    let is_over = |cable: &mut Cable| {
        let connection = cable.boards[0].owned(CLIENT);
        connection.is_none_or(|connection| connection.is_over())
    };
    assert!(cable.wait(600_000, is_over));
}

/// Identifier, state, and bytes that have not been read and acknowledged, of each connection.
fn list(board: &Host) -> Vec<(u64, &'static str, usize, usize)> {
    let known = board.connections();
    known
        .map(|info| (info.id, info.state, info.received, info.outgoing))
        .collect()
}

#[test]
fn what_connections_are_doing_is_known() {
    let mut cable = Cable::new([board(1, 1, "one"), board(2, 2, "two")], 0);
    cable.connect();
    let infos: Vec<_> = cable.boards[1].connections().collect();
    assert_eq!((infos[0].port, infos[0].remote.0), (WEB, address(1)));
    assert_eq!(list(&cable.boards[0]), [(CLIENT, "open", 0, 0)]);

    // Nobody takes the second one.
    cable.boards[0].open(1, (address(2), WEB)).unwrap();
    assert_eq!(list(&cable.boards[0])[1], (1, "opening", 0, 0));
    assert!(cable.wait(5_000, |cable| cable.boards[1].has_pending(LISTENER)));
    assert_eq!(list(&cable.boards[1])[1], (LISTENER, "pending", 0, 0));

    cable.boards[0].owned(CLIENT).unwrap().write(b"hello");
    assert_eq!(list(&cable.boards[0])[0], (CLIENT, "open", 0, 5));
    cable.wait(2_000, |_| false);
    assert_eq!(list(&cable.boards[0])[0], (CLIENT, "open", 0, 0));
    assert_eq!(list(&cable.boards[1])[0], (SERVER, "open", 5, 0));

    // One end leaves, and then the other one.
    cable.boards[0].release(CLIENT);
    cable.wait(2_000, |_| false);
    assert_eq!(list(&cable.boards[0])[0], (CLIENT, "closing", 0, 0));
    assert_eq!(list(&cable.boards[1])[0], (SERVER, "left", 5, 0));
    cable.boards[1].release(SERVER);
    cable.wait(2_000, |_| false);
    assert_eq!(list(&cable.boards[0])[0], (CLIENT, "finished", 0, 0));
    cable.wait(120_000, |_| false);
    assert_eq!(list(&cable.boards[0]), [(1, "open", 0, 0)]);

    // A program can take a while to notice that it has been lost.
    cable.losses = 100;
    cable.boards[0].owned(1).unwrap().write(b"hello");
    assert!(cable.wait(600_000, |cable| list(&cable.boards[0])[0].1 == "lost"));
}

#[test]
fn a_board_connects_to_itself() {
    let mut cable = Cable::new([board(1, 1, "one"), board(2, 2, "two")], 0);
    assert!(cable.wait(30_000, |cable| cable.boards[0].name().is_some()));
    for name in ["localhost", "one.local", "ONE.local"] {
        assert!(cable.boards[0].is_own_name(name), "{name}");
    }
    assert!(!cable.boards[0].is_own_name("two.local"));
    cable.boards[0].listen(LISTENER, WEB);
    let remotes = [address(1), Ipv4Addr::LOCALHOST];
    for (remote, client) in remotes.into_iter().zip([300, 302]) {
        let server = client + 1;
        let board = &mut cable.boards[0];
        board.open(client, (remote, WEB)).unwrap();
        assert!(cable.wait(5_000, |cable| cable.boards[0].take(LISTENER, server)));
        let sent = [cable.random.bytes(500_000), cable.random.bytes(300_000)];
        let (mut written, mut received) = ([0; 2], [vec![], vec![]]);
        let mut turns = 0;
        let is_done = cable.wait(1_000_000, |cable| {
            turns += 1;
            for (index, id) in [client, server].into_iter().enumerate() {
                let connection = cable.boards[0].owned(id).unwrap();
                assert_eq!(connection.remote().0, address(1));
                let left = &sent[index][written[index]..];
                let size = left.len().min(connection.room());
                connection.write(&left[..size]);
                written[index] += size;
                let size = connection.received();
                received[1 - index].extend(connection.read(size));
            }
            // Nothing goes out.
            assert!(cable.frames.iter().all(|(.., frame)| frame[23] != 6));
            (0..2).all(|index| received[index].len() == sent[index].len())
        });
        // A program can leave 64 KiB each time, and nothing has to wait for more than that.
        assert!(is_done && received == sent && turns < 50, "{turns}");

        cable.boards[0].release(client);
        let is_finished = |cable: &mut Cable| cable.boards[0].owned(server).unwrap().is_finished();
        assert!(cable.wait(5_000, is_finished));
        cable.boards[0].release(server);
        cable.wait(5_000, |_| false);
    }

    // Until it has been accepted, nothing can be sent.
    let board = &mut cable.boards[0];
    board.open(310, (address(1), WEB)).unwrap();
    assert!(!board.owned(310).unwrap().can_send());
    assert!(cable.wait(5_000, |cable| {
        cable.boards[0].owned(310).unwrap().can_send()
    }));
    assert!(cable.boards[0].owned(310).unwrap().is_open());
    assert!(cable.boards[0].take(LISTENER, 311));
    for id in [310, 311] {
        cable.boards[0].release(id);
    }
    cable.wait(5_000, |_| false);

    // Where nobody listens, not even the connection itself.
    for port in [WEB + 1, 50_000] {
        for id in 200..300 {
            cable.boards[0].open(id, (address(1), port)).unwrap();
            let was_refused = |cable: &mut Cable| cable.boards[0].owned(id).unwrap().was_refused();
            assert!(cable.wait(5_000, was_refused));
            assert!(
                cable.boards[0].owned(id).unwrap().can_send(),
                "it has to be told"
            );
            cable.boards[0].release(id);
        }
    }
    // Somebody else cannot pass for the board.
    assert!(cable.wait(30_000, |cable| cable.boards[1].address().is_some()));
    assert!(!cable.boards[0].has_pending(LISTENER));
}

#[test]
fn boards_do_not_share_address_nor_name() {
    let mut cable = Cable::new([board(1, 1, "zeroos"), board(2, 2, "zeroos")], 0);
    let has_names = |cable: &mut Cable| cable.boards.iter().all(|board| board.name().is_some());
    assert!(cable.wait(60_000, has_names));
    let mut names = cable.boards.each_ref().map(|board| board.name().unwrap());
    names.sort();
    assert_eq!(names, ["zeroos-2.local", "zeroos.local"]);

    // Another name that both want, for some program: one has it, and the other waits for it.
    for board in &mut cable.boards {
        board.add_name(1, "lamp".into());
    }
    let is_lamp = |board: &Host| board.is_own_name("LAMP.local");
    assert!(cable.wait(5_000, |cable| cable.boards.iter().any(is_lamp)));
    cable.wait(200_000, |_| false);
    let with_it = cable.boards.each_ref().map(is_lamp);
    assert!(with_it[0] != with_it[1]);
    let count = |cable: &Cable, wanted: fn(&mdns::Event) -> bool| {
        let is_wanted = |notice: &&Notice| matches!(notice, Notice::OtherName(e) if wanted(e));
        let all = cable.notices.each_ref();
        all.map(|notices| notices.iter().filter(is_wanted).count())
    };
    let owner = usize::from(with_it[1]);
    let named =
        |event: &mdns::Event| matches!(event, mdns::Event::Named(name) if name == "lamp.local");
    let taken = |event: &mdns::Event| matches!(event, mdns::Event::Taken(..));
    assert_eq!(count(&cable, named)[owner], 1);
    assert_eq!(count(&cable, taken)[owner], 0);
    assert_eq!(count(&cable, named)[1 - owner], 0);
    assert_eq!(count(&cable, taken)[1 - owner], 1, "it is told once");
    cable.boards[owner].remove_name(1);
    assert!(!is_lamp(&cable.boards[owner]));
    assert!(cable.wait(70_000, |cable| is_lamp(&cable.boards[1 - owner])));
    // That of the board does not need anything else.
    let own = cable.boards[0].name().unwrap();
    cable.boards[0].add_name(2, "zeroos".into());
    cable.boards[0].remove_name(2);
    cable.wait(10_000, |_| false);
    assert_eq!(cable.boards[0].name(), Some(own));

    // The same address, starting at the same time: only one of them takes it, and the other says so.
    let mut cable = Cable::new([board(1, 1, "one"), board(2, 1, "two")], 0);
    cable.wait(200_000, |_| false);
    let addresses = cable.boards.each_ref().map(|board| board.address());
    assert_eq!(addresses, [Some(address(1)), None]);
    let is_taken = |notice: &Notice| matches!(notice, Notice::AddressTaken(..));
    let counts = cable.notices.each_ref();
    let counts = counts.map(|notices| notices.iter().filter(|notice| is_taken(notice)).count());
    assert_eq!(counts, [0, 1]);
}

#[test]
fn strange_frames_do_not_break_the_kernel() {
    let mut cable = Cable::new([board(1, 1, "one"), board(2, 2, "two")], 0);
    cable.connect();
    cable.boards[0].owned(CLIENT).unwrap().write(&[1; 5_000]);
    let mut samples = vec![];
    cable.boards[0].start_sweep(cable.now).unwrap();
    for id in 0..200 {
        let _ = cable.boards[0].ping(id, address(2), 64, 20);
        cable.step();
        samples.extend(cable.frames.iter().map(|(.., frame)| frame.clone()));
    }
    let mut random = Random::new(9);
    for _ in 0..100_000 {
        let mut frame = samples[random.below(samples.len())].clone();
        for _ in 0..random.below(4) {
            let place = random.below(frame.len().min(80));
            frame[place] = [0, 0xFF, random.next() as u8][random.below(3)];
        }
        frame.truncate(random.below(3 * frame.len()));
        cable.now += 1;
        let index = random.below(2);
        cable.boards[index].receive(&frame, cable.now);
        cable.boards[index].poll(cable.now);
        while cable.boards[index].next_outgoing().is_some() {}
    }
}

#[test]
fn pings_come_back() {
    let mut cable = Cable::new([board(1, 1, "one"), board(2, 2, "two")], 0);
    cable.connect();
    let places = [address(2), address(1), Ipv4Addr::LOCALHOST, address(3)];
    for (id, (place, size)) in (0..).zip(places.map(|place| (place, MAX_SIZE))) {
        cable.boards[0].ping(id, place, 64, size).unwrap();
    }
    assert!(cable.boards[0].is_measuring(cable.now));
    cable.wait(3_000, |_| false);
    let echoes = [0, 1, 2, 3].map(|id| cable.boards[0].echo(id));
    let (remote, own) = (echoes[0].unwrap(), echoes[1].unwrap());
    assert_eq!(
        (remote.outcome, remote.source),
        (Outcome::Reply, address(2))
    );
    assert!((2..=100).contains(&remote.time), "{}", remote.time);
    assert_eq!((own.outcome, own.source), (Outcome::Reply, address(1)));
    assert_eq!(echoes[2], echoes[1]);
    assert!(echoes[3].is_none() && !cable.boards[0].is_measuring(cable.now));
    // There is no gateway.
    let board = &mut cable.boards[0];
    for place in [[9, 9, 9, 9], [255; 4], [224, 0, 0, 1], [0; 4]] {
        assert!(board.ping(9, place.into(), 64, 0).is_err(), "{place:?}");
    }
    (0..4).for_each(|id| board.end_ping(id));
    assert!((10..42).all(|id| board.ping(id, address(2), 64, 0).is_ok()));
    assert!(board.ping(42, address(2), 64, 0).is_err());
    board.end_ping(10);
    assert!(board.ping(42, address(2), 64, 0).is_ok());
}

/// A packet for the board that says what has happened to the one in `frame`.
fn complaint(frame: &[u8], kind: [u8; 2]) -> Vec<u8> {
    let mut message = [&kind[..], &[0; 6], &frame[14..42]].concat();
    let sum = checksum(&message);
    message[2..4].copy_from_slice(&sum.to_be_bytes());
    let mut packet = vec![
        0x45,
        0,
        0,
        20 + message.len() as u8,
        0,
        0,
        0,
        0,
        200,
        1,
        0,
        0,
    ];
    packet.extend([[10, 0, 0, 1], address(1).octets()].concat());
    let sum = checksum(&packet);
    packet[10..12].copy_from_slice(&sum.to_be_bytes());
    packet.extend(message);
    ethernet(BOARD, OWN, [8, 0], &packet)
}

#[test]
fn computers_are_woken_up() {
    let mut sender = Sender::new();
    sender.connect(1, true);
    while sender.board.next_outgoing().is_some() {}
    let mac = [0xA8, 0xA1, 0x59, 1, 2, 3];
    sender.board.wake(mac).unwrap();
    let frame = sender.board.next_outgoing().unwrap();
    assert_eq!((&frame[..6], &frame[12..14]), (&[0xFF; 6][..], &[8, 0][..]));
    assert_eq!((frame[23], &frame[30..34]), (17, &[0xFF; 4][..]));
    assert_eq!(frame[42..], [&[0xFF; 6][..], &mac.repeat(16)].concat());
    assert!(sender.board.next_outgoing().is_none());
}

#[test]
fn routers_on_the_way_are_found() {
    let mut sender = Sender::new();
    // So that it knows where the other device is.
    sender.connect(1, true);
    for (id, kind, hops) in [(10, [11, 0], 3), (11, [3, 1], 64)] {
        sender.board.ping(id, address(9), hops, 20).unwrap();
        sender.board.poll(sender.now);
        let mut frames = std::iter::from_fn(|| sender.board.next_outgoing());
        let frame = frames.find(|frame| frame[23] == 1).unwrap();
        assert_eq!(frame[22], hops);
        assert_eq!(
            checksum(&frame[34..]),
            0xFFFF,
            "it is what this gives when it is right"
        );
        let good = complaint(&frame, kind);
        // About another ping, about another destination and with something changed.
        let mut others = [frame.clone(), frame.clone()].map(|mut other| {
            other[14 + 24] ^= 1;
            other
        });
        others[1] = frame.clone();
        others[1][14 + 19] ^= 1;
        let mut wrong = others.map(|other| complaint(&other, kind)).to_vec();
        wrong.push(good.clone());
        *wrong[2].last_mut().unwrap() ^= 1;
        for wrong in wrong {
            sender.board.receive(&wrong, sender.now + 5);
            assert!(sender.board.echo(id).is_none());
        }
        sender.board.receive(&good, sender.now + 7);
        let echo = sender.board.echo(id).unwrap();
        assert_eq!((echo.source, echo.time), ([10, 0, 0, 1].into(), 7));
        assert_eq!(echo.hops, 200);
        assert_eq!(echo.outcome == Outcome::Expired, kind[0] == 11);
        assert_eq!(
            matches!(echo.outcome, Outcome::Unreachable(_)),
            kind[0] == 3
        );
    }
}

#[test]
fn the_devices_of_the_network_are_found() {
    // Some of the questions are lost, but not all of them.
    for losses in [0, 20] {
        let mut cable = Cable::new([board(1, 1, "one"), board(2, 2, "two")], losses);
        let has_addresses =
            |cable: &mut Cable| cable.boards.iter().all(|board| board.address().is_some());
        assert!(cable.wait(60_000, has_addresses));
        cable.boards[0].start_sweep(cable.now).unwrap();
        let start = cable.now;
        let is_over = |cable: &mut Cable| !cable.boards[0].sweep().unwrap().is_running();
        assert!(cable.wait(30_000, is_over));
        assert!(cable.now - start < 10_000, "{}", cable.now - start);
        let sweep = cable.boards[0].sweep().unwrap();
        assert_eq!((sweep.first, sweep.last), (address(1), address(254)));
        let found: Vec<_> = sweep
            .devices
            .iter()
            .map(|one| (one.address, one.mac[5]))
            .collect();
        assert!(
            losses > 0 || found == [(address(1), 1), (address(2), 2)],
            "{found:?}"
        );
        assert!(found.len() <= 3, "{found:?}");
        assert_eq!(sweep.progress(), 100);
    }
}

/// Answer with these records: name, kind, lifetime and content.
fn tell(records: &[(&str, u8, u8, &[u8])]) -> Vec<u8> {
    let mut message = vec![0, 0, 0x84, 0, 0, 0, 0, records.len() as u8, 0, 0, 0, 0];
    for (name, kind, lifetime, content) in records {
        message.extend(encoded(name));
        message.extend([0, *kind, 0x80, 1, 0, 0, 0, *lifetime, 0, content.len() as u8]);
        message.extend(*content);
    }
    message
}

/// The parts of the name are separated by `/`, as they can have dots.
fn encoded(name: &str) -> Vec<u8> {
    let labels = name.split('/');
    let labels = labels.map(|label| [&[label.len() as u8], label.as_bytes()].concat());
    [labels.collect::<Vec<_>>().concat(), vec![0]].concat()
}

#[test]
fn services_are_found_little_by_little() {
    const POINTER: u8 = 12;
    const TEXT: u8 = 16;
    const SERVICE: u8 = 33;
    const ALL: &str = "_services/_dns-sd/_udp/local";
    let mut browser = Browser::new(0);
    let mut now = 0;
    // What it asks for the next time, all together.
    let mut ask = |browser: &mut Browser| {
        now = browser.deadline();
        let messages = browser.poll(now);
        assert!(messages.iter().all(|one| one.content.len() <= 1_400));
        assert!(messages.iter().all(|one| one.destination == (mdns::GROUP, mdns::PORT)));
        messages.iter().flat_map(|one| one.content.clone()).collect::<Vec<u8>>()
    };
    let wants = |asked: &[u8], name: &str, kind: u8| {
        let question = [encoded(name), vec![0, kind]].concat();
        asked.windows(question.len()).any(|part| part == question)
    };

    let asked = ask(&mut browser);
    assert!(wants(&asked, ALL, POINTER) && wants(&asked, "_ipp/_tcp/local", POINTER));
    browser.receive(&tell(&[(ALL, POINTER, 9, &encoded("_ink/_tcp/local"))]));
    let asked = ask(&mut browser);
    assert!(wants(&asked, "_ink/_tcp/local", POINTER));
    let name = "Dr. Ink/_ink/_tcp/local";
    browser.receive(&tell(&[("_INK/_tcp/local", POINTER, 9, &encoded(name))]));
    let asked = ask(&mut browser);
    assert!(wants(&asked, name, SERVICE) && wants(&asked, name, TEXT));
    let place = [&[0, 0, 0, 0, 2, 119][..], &encoded("ink/local")].concat();
    browser.receive(&tell(&[
        (name, SERVICE, 9, &place),
        (name, TEXT, 9, b"\x04a=b=\0\x01c"),
    ]));
    let asked = ask(&mut browser);
    assert!(!wants(&asked, name, SERVICE) && wants(&asked, "ink/local", 1));
    browser.receive(&tell(&[("ink/local", 1, 9, &[192, 168, 1, 7])]));
    let service = Service {
        name: "Dr. Ink".into(),
        kind: "_ink._tcp".into(),
        host: "ink.local".into(),
        port: Some(631),
        address: Some(address(7)),
        text: vec!["a=b=".into(), "c".into()],
    };
    assert_eq!(browser.services().collect::<Vec<_>>(), [service]);
    assert!(!wants(&ask(&mut browser), "ink/local", 1));

    // One that says goodbye, others that are not services, and a question.
    let other = encoded("Other/_ink/_tcp/local");
    let mut question = tell(&[("_ink/_tcp/local", POINTER, 9, &other)]);
    question[2] = 0;
    browser.receive(&question);
    browser.receive(&tell(&[
        ("_ink/_tcp/local", POINTER, 9, &encoded("ink/local")),
        (ALL, POINTER, 9, &encoded("local")),
        ("_ink/_tcp/local", POINTER, 0, &encoded(name)),
    ]));
    assert_eq!(browser.services().count(), 0);
    assert!(browser.is_running() && ask(&mut browser).is_empty());
    assert!(!browser.is_running() && browser.progress() == 100);
    browser.receive(&tell(&[("_ink/_tcp/local", POINTER, 9, &other)]));
    assert_eq!(browser.services().count(), 0, "it is over");
}

#[test]
fn strange_services_do_not_break_the_kernel() {
    let mut random = Random::new(11);
    let mut browser = Browser::new(0);
    let place = [&[0; 6][..], &encoded("a/local")].concat();
    let good = tell(&[
        ("_a/_tcp/local", 12, 9, &encoded("b/_a/_tcp/local")),
        ("b/_a/_tcp/local", 33, 9, &place),
        ("b/_a/_tcp/local", 16, 9, b"\x01c"),
        ("a/local", 1, 9, &[1, 2, 3, 4]),
    ]);
    for _ in 0..50_000 {
        let mut message = good.clone();
        for _ in 0..random.below(6) {
            let place = random.below(message.len());
            message[place] = [0, 0xC0, 0xFF, random.next() as u8][random.below(4)];
        }
        message.truncate(1 + random.below(2 * message.len()));
        browser.receive(&message);
    }
    assert!(browser.services().count() <= 500);
    while browser.is_running() {
        let messages = browser.poll(browser.deadline());
        assert!(messages.len() <= 16);
    }
}

#[test]
fn only_a_part_of_a_large_network_is_searched() {
    let range = |own: [u8; 4], prefix| {
        let own = crate::probe::Device {
            address: own.into(),
            mac: BOARD,
        };
        let mut sweep = Sweep::new(own, prefix, 0);
        let ends = [sweep.first, sweep.last].map(|end| end.octets());
        let (mut count, mut now, mut before) = (0, 0, 0);
        while sweep.is_running() {
            now = sweep.deadline();
            assert!(sweep.poll(now) != Some(own.address));
            assert!((before..=100).contains(&sweep.progress()));
            before = sweep.progress();
            count += 1;
            assert!(count < 5_000);
        }
        assert!(now < 20_000, "{now}");
        (ends, sweep.is_partial)
    };
    assert_eq!(
        range([192, 168, 1, 7], 24),
        ([[192, 168, 1, 1], [192, 168, 1, 254]], false)
    );
    assert_eq!(
        range([10, 1, 2, 3], 8),
        ([[10, 1, 0, 0], [10, 1, 3, 255]], true)
    );
    assert_eq!(
        range([10, 0, 2, 3], 8),
        ([[10, 0, 0, 1], [10, 0, 3, 255]], true)
    );
    assert_eq!(
        range([10, 0, 2, 3], 22),
        ([[10, 0, 0, 1], [10, 0, 3, 254]], false)
    );
    assert_eq!(
        range([10, 0, 0, 2], 30),
        ([[10, 0, 0, 1], [10, 0, 0, 2]], false)
    );
    assert_eq!(
        range([10, 0, 0, 2], 31),
        ([[10, 0, 0, 2], [10, 0, 0, 3]], false)
    );
    assert_eq!(
        range([10, 0, 0, 2], 32),
        ([[10, 0, 0, 2], [10, 0, 0, 2]], false)
    );
    assert_eq!(
        range([1, 0, 0, 2], 0),
        ([[1, 0, 0, 0], [1, 0, 3, 255]], true)
    );
}

/// What the router answers to a request for an address. `kind`: 2, offered; 5, accepted.
fn lease(request: &[u8], kind: u8) -> Vec<u8> {
    let mut answer = vec![0; 240];
    answer[..4].copy_from_slice(&[2, 1, 6, 0]);
    answer[4..8].copy_from_slice(&request[4..8]);
    answer[16..20].copy_from_slice(&address(50).octets());
    answer[28..34].copy_from_slice(&request[28..34]);
    answer[236..].copy_from_slice(&[99, 130, 83, 99]);
    answer.extend([53, 1, kind, 54, 4, 192, 168, 1, 1, 51, 4, 0, 0, 0x0E, 0x10]);
    answer.extend([
        1, 4, 255, 255, 255, 0, 3, 4, 192, 168, 1, 1, 6, 4, 9, 9, 9, 9, 255,
    ]);
    answer
}

#[test]
fn the_router_gives_an_address() {
    let mut client = dhcp::Client::new([2, 0, 0, 0, 0, 1], "zeroos".into(), 1234);
    let offer = lease(&client.poll(0).unwrap().content, 2);
    client.receive(&offer[..100], 5);
    let mut other = offer.clone();
    other[4] ^= 1;
    client.receive(&other, 5);
    assert!(
        client.poll(6).is_none(),
        "it has taken an answer for somebody else"
    );
    client.receive(&offer, 10);
    let request = client.poll(10).unwrap().content;
    client.receive(&lease(&request, 5), 20);
    let config = client.lease().unwrap().config;
    assert_eq!((config.address, config.prefix), (address(50), 24));
    assert_eq!(config.gateway, Some(address(1)));
    assert_eq!(config.name_server, Some(Ipv4Addr::new(9, 9, 9, 9)));
    // It lasts for an hour. It is renewed halfway, and lost at the end.
    assert!(client.poll(1_799_000).is_none());
    let request = client.poll(client.deadline()).unwrap();
    assert_eq!(request.server, Some(address(1)));
    let (now, end) = (client.deadline() - 1, 20 + 3_600_000);
    client.receive(&lease(&request.content, 5), now);
    assert!(client.deadline() > now + 1_700_000);
    while client.deadline() < now + 3_600_000 {
        assert!(client.lease().is_some());
        client.poll(client.deadline());
    }
    client.poll(now + 3_600_000);
    assert!(client.lease().is_none() && now < end);
}

#[test]
fn names_are_looked_up() {
    let mut lookup = Lookup::new("example.com".into(), address(1), random());
    let request = lookup.poll(0).unwrap().ok().unwrap();
    assert!(
        request
            .content
            .ends_with(b"\x07example\x03com\0\0\x01\0\x01")
    );
    let answer = |last: &[u8]| {
        let mut answer = request.content.clone();
        answer[2..8].copy_from_slice(&[0x81, 0x80, 0, 1, 0, 1]);
        answer.extend([0xC0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
        answer.extend(last);
        answer
    };
    let receive = |source, content: &[u8]| {
        lookup.receive(&Reply {
            source: (source, 53),
            destination_port: request.source_port,
            content,
        })
    };
    let good = answer(&[93, 184, 216, 34]);
    let found = Some(Ok(Ipv4Addr::new(93, 184, 216, 34)));
    assert!(receive(address(1), &good) == found);
    assert!(receive(address(2), &good).is_none(), "from another server");
    let mut other = good.clone();
    other[0] ^= 1;
    assert!(receive(address(1), &other).is_none(), "to another question");
    // It must not panic nor go on forever, whatever arrives.
    let mut random = Random::new(10);
    for _ in 0..50_000 {
        let mut content = good.clone();
        for _ in 0..1 + random.below(4) {
            let place = random.below(content.len());
            content[place] = [0xC0, random.next() as u8][random.below(2)];
        }
        content.truncate(1 + random.below(2 * content.len()));
        receive(address(1), &content);
    }
    // Without an answer, it gives up.
    let mut now = 0;
    while lookup.poll(now).is_none_or(|request| request.is_ok()) {
        now = lookup.deadline();
    }
    assert!(now < 60_000);
    assert!(dns::is_name("a-1.example.com") && !dns::is_name("a..b") && !dns::is_name(""));
}

#[test]
fn everything_about_a_name_is_read() {
    let question = |kind: &str, server| dns::Question {
        name: "example.com".into(),
        kind: dns::kind(kind).unwrap(),
        server,
    };
    let mut lookup = Lookup::ask(question("mx", (address(1), 53)), random());
    let request = lookup.poll(0).unwrap().ok().unwrap();
    // The record that says that long answers are welcome goes after the question.
    assert_eq!(request.content.len(), 12 + 17 + 11);
    let record = |kind: u8, content: &[u8]| {
        let head = [0xC0, 12, 0, kind, 0, 1, 0, 0, 1, 0, 0, content.len() as u8];
        [&head, content].concat()
    };
    let build = |flags: u8, records: &[Vec<u8>]| {
        let mut answer = request.content[..29].to_vec();
        answer[2..12].copy_from_slice(&[flags, 0x80, 0, 1, 0, records.len() as u8, 0, 0, 0, 0]);
        answer.extend(records.concat());
        answer
    };
    let receive = |content: &[u8]| {
        lookup.answer(&Reply {
            source: (address(1), 53),
            destination_port: request.source_port,
            content,
        })
    };
    let six = [0x20, 1, 0x0D, 0xB8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
    let all = [
        (
            15,
            &b"\0\x0A\x04mail\xC0\x0C"[..],
            "MX",
            "10 mail.example.com",
        ),
        (28, &six, "AAAA", "2001:db8::1"),
        (5, b"\x03www\xC0\x0C", "CNAME", "www.example.com"),
        (16, b"\x02ab\0\x03c d", "TXT", "abc d"),
        (
            33,
            b"\0\x01\0\x02\0\x50\xC0\x0C",
            "SRV",
            "1 2 80 example.com",
        ),
        (
            6,
            b"\x02ns\xC0\x0C\x02me\xC0\x0C\0\0\x01\0",
            "SOA",
            "ns.example.com me.example.com 256",
        ),
        (1, &[1, 2, 3, 4], "A", "1.2.3.4"),
    ];
    let records: Vec<_> = all
        .iter()
        .map(|(kind, content, ..)| record(*kind, content))
        .collect();
    let good = build(0x81, &records);
    let answer = receive(&good).unwrap().unwrap();
    assert_eq!(answer.address(), Ok([1, 2, 3, 4].into()));
    assert!(!answer.is_partial);
    assert_eq!(answer.records.len(), all.len());
    for (record, (.., kind, value)) in answer.records.iter().zip(all) {
        assert_eq!((record.kind, &*record.value), (kind, value));
        assert_eq!((&*record.name, record.lifetime), ("example.com", 256));
    }
    // One that is not known, one that says nothing, and one that did not fit.
    let others = build(0x81, &[record(99, b"?"), record(1, b"?")]);
    assert_eq!(receive(&others).unwrap().unwrap().records, []);
    assert!(
        receive(&build(0x83, &records)[..60])
            .unwrap()
            .unwrap()
            .is_partial
    );
    // A name that leads to itself.
    let endless = build(0x81, &[record(5, &[0xC0, 41])]);
    assert_eq!(receive(&endless).unwrap().unwrap().records, []);
    let mut random = Random::new(11);
    for _ in 0..50_000 {
        let mut content = good.clone();
        for _ in 0..1 + random.below(4) {
            let place = random.below(content.len());
            content[place] = [0xC0, random.next() as u8][random.below(2)];
        }
        content.truncate(1 + random.below(2 * content.len()));
        receive(&content);
    }
    assert_eq!(
        dns::reverse_name([1, 2, 3, 4].into()),
        "4.3.2.1.in-addr.arpa"
    );
    assert!(dns::can_ask("_dmarc.example.com") && !dns::can_ask("a..b") && !dns::can_ask("a b"));

    // On the local network anybody can answer, but only from the right port.
    let lookup = Lookup::ask(question("a", (mdns::GROUP, mdns::PORT)), self::random());
    let mut lookup = lookup;
    let request = lookup.poll(0).unwrap().ok().unwrap();
    let mut answer = request.content.clone();
    answer[2..8].copy_from_slice(&[0x84, 0, 0, 1, 0, 1]);
    answer.extend([0xC0, 12, 0, 1, 0x80, 1, 0, 0, 0, 10, 0, 4, 192, 168, 1, 7]);
    for (port, expected) in [(mdns::PORT, Some(Ok(address(7)))), (53, None)] {
        let found = lookup.receive(&Reply {
            source: (address(7), port),
            destination_port: request.source_port,
            content: &answer,
        });
        assert!(found == expected);
    }
}

#[test]
fn the_time_arrives() {
    /// From 1900 to 1970.
    const BEFORE: u64 = 2_208_988_800;
    let mut client = ntp::Client::new("192.168.1.1".into(), None, random);
    let now = client.deadline();
    let request = client.poll(now).unwrap().ok().unwrap();
    assert_eq!(request.destination, (address(1), 123));
    let time = 1_800_000_000;
    let mut answer = vec![0; 48];
    answer[..4].copy_from_slice(&[0x24, 2, 6, 0xEC]);
    answer[12..16].copy_from_slice(&[127, 0, 0, 1]);
    answer[24..32].copy_from_slice(&request.content[40..48]);
    for place in [16, 32, 40] {
        answer[place..place + 4].copy_from_slice(&((time + BEFORE) as u32).to_be_bytes());
    }
    let mut receive = |content: &[u8]| {
        let reply = Reply {
            source: (address(1), 123),
            destination_port: request.source_port,
            content,
        };
        client.receive(&reply, now + 40)
    };
    let mut other = answer.clone();
    other[24] ^= 1;
    assert!(receive(&other).is_none(), "to another question");
    let ntp::Outcome::BootTime(start) = receive(&answer).expect("the time") else {
        panic!("it is not the time");
    };
    // The answer was halfway when the server wrote it.
    assert_eq!(start, time * 1000 - now - 20);
}
