//! Network: two boards on a cable that loses, repeats, changes and delays what goes through it, and
//! the servers of the router.

use crate::{
    Random, dhcp,
    dns::{self, Lookup},
    net::{Config, Host, Notice, Reply},
    ntp,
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
                let size = connection
                    .received()
                    .len()
                    .min(1 + random() as usize % 9_000);
                received[index].extend(connection.read(size));
                if pause > 0 && connection.received().is_empty() {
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
                let size = connection.received().len();
                received[1 - index].extend(connection.read(size));
            }
            // Nothing goes out.
            assert!(cable.frames.iter().all(|(.., frame)| frame[23] != 6));
            (0..2).all(|index| received[index].len() == sent[index].len())
        });
        // A program can leave 16 KiB each time, and nothing has to wait for more than that.
        assert!(is_done && received == sent && turns < 50, "{turns}");

        cable.boards[0].release(client);
        let is_finished = |cable: &mut Cable| cable.boards[0].owned(server).unwrap().is_finished();
        assert!(cable.wait(5_000, is_finished));
        cable.boards[0].release(server);
        cable.wait(5_000, |_| false);
    }

    // Where nobody listens, not even the connection itself.
    for port in [WEB + 1, 50_000] {
        for id in 200..300 {
            cable.boards[0].open(id, (address(1), port)).unwrap();
            let was_refused = |cable: &mut Cable| cable.boards[0].owned(id).unwrap().was_refused();
            assert!(cable.wait(5_000, was_refused));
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
    for _ in 0..200 {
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
