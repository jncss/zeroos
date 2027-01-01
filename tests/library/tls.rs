//! Encrypted connections, compared with other implementations: see tls/make.py.

use super::{base64::decode, *};
use tls::{
    Connection, Start,
    authorities::{self, Authorities},
    certificate::{self, Name},
    cipher::Cipher,
    hash::Hash,
    older::Connection as Older,
    signature::{PublicKey, Scheme},
    x25519,
};

/// When the made-up certificates are valid: in January 2027.
pub const NOW: u64 = 1_800_000_000;

const CERTIFICATES: &str = include_str!("../tls/certificates.txt");
const RECORDINGS: [&str; 2] = [
    include_str!("../tls/recording-chacha.txt"),
    include_str!("../tls/recording-gcm.txt"),
];

pub fn from_hex(text: &str) -> Vec<u8> {
    let digits = text.trim_matches('-').as_bytes().chunks(2);
    digits
        .map(|two| u8::from_str_radix(str::from_utf8(two).unwrap(), 16).unwrap())
        .collect()
}

fn to_hex(data: &[u8]) -> String {
    data.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn tls_parts_give_the_same_as_others() {
    let mut count = 0;
    for line in include_str!("../tls/vectors.txt").lines() {
        let (kind, rest) = line.split_once(' ').unwrap();
        let data: Vec<_> = rest.split(' ').map(from_hex).collect();
        let hash = |data: &[u8]| [Hash::Sha256, Hash::Sha384, Hash::Sha512][usize::from(data[0])];
        let check_hash = |hash: Hash| {
            let (first, second) = data[0].split_at(data[0].len() / 3);
            hash.digest(&[first, second]) == data[1]
        };
        let check_cipher = |cipher: Cipher| {
            let [key, nonce, header, content, sealed] = &data[..] else {
                panic!("{line}");
            };
            let nonce = nonce[..].try_into().unwrap();
            let mut result = content.clone();
            cipher.seal(key, nonce, header, &mut result);
            assert_eq!(&result, sealed, "{line}");
            for i in 0..sealed.len() {
                let mut broken = sealed.clone();
                broken[i] ^= 1 << (i % 8);
                let before = broken.clone();
                assert!(!cipher.open(key, nonce, header, &mut broken), "{line}");
                assert_eq!(broken, before);
            }
            assert!(!cipher.open(key, nonce, b"another header", &mut result.clone()));
            assert!(!cipher.open(key, nonce, header, &mut result[..15].to_vec()));
            cipher.open(key, nonce, header, &mut result) && result == *content
        };
        let check_signature = |scheme: Scheme| {
            let key = PublicKey::read(&data[1]);
            let is_right = key.is_some_and(|key| key.verify(scheme, &[&data[2]], &data[3]));
            is_right == (data[4] == [1])
        };
        let is_right = match kind {
            "sha256" => check_hash(Hash::Sha256),
            "sha384" => check_hash(Hash::Sha384),
            "sha512" => check_hash(Hash::Sha512),
            "chacha" => check_cipher(Cipher::ChaCha20Poly1305),
            "gcm" => check_cipher(Cipher::Aes128Gcm),
            "x25519" => {
                let [secret, other] = [0, 2].map(|i| data[i][..].try_into().unwrap());
                let shared = x25519::shared_key(&secret, &other);
                x25519::public_key(&secret)[..] == data[1]
                    && shared.map_or(Vec::new(), Vec::from) == data[3]
            }
            "pkcs1" => check_signature(Scheme::Pkcs1(hash(&data[0]))),
            "pss" => check_signature(Scheme::Pss(hash(&data[0]))),
            "ecdsa" => check_signature(Scheme::Ecdsa(hash(&data[0]))),
            _ => false,
        };
        assert!(is_right, "{line}");
        count += 1;
    }
    assert!(count > 100);
}

fn trusted() -> Authorities {
    Authorities(CERTIFICATES.split("\n\n").next().unwrap())
}

fn is_trusted(chain: &[Vec<u8>], server: &str, now: u64) -> bool {
    let chain: Vec<_> = chain.iter().map(|one| &one[..]).collect();
    let name = Name::new(server).unwrap();
    certificate::check(&chain, &name, now, trusted()).is_some()
}

#[test]
fn tls_certificates_that_are_wrong_are_not_trusted() {
    let (_, cases) = CERTIFICATES.split_once("\n\n").unwrap();
    for line in cases.lines() {
        let mut parts = line.split(' ');
        let [title, expected, server] = [(); 3].map(|()| parts.next().unwrap());
        let chain: Vec<_> = parts.map(|one| decode(one).unwrap()).collect();
        let is_right = expected == "right";
        assert_eq!(
            is_trusted(&chain, server, NOW),
            is_right,
            "{title} {server}"
        );
        // Ten years later they have expired, and before June 2026 they do not work yet.
        assert!(
            !is_trusted(&chain, server, NOW + 10 * 365 * 86_400),
            "{title}"
        );
        assert!(!is_trusted(&chain, server, 1_780_271_999), "{title}");
        if !["normal", "rsa"].contains(&title) {
            continue;
        }
        assert!(is_trusted(&chain, server, 1_780_272_000));
        // Any change, or anything missing.
        for (i, one) in chain.iter().enumerate() {
            for place in 0..one.len() {
                let mut broken = chain.clone();
                broken[i][place] ^= 1 << (place % 8);
                assert!(!is_trusted(&broken, server, NOW), "{title}: {i}, {place}");
                broken[i] = one[..place].to_vec();
                assert!(!is_trusted(&broken, server, NOW), "{title}: {i}, {place}");
            }
        }
    }
    assert!(!is_trusted(&[], "server.test", NOW));
}

#[test]
fn tls_names_of_servers() {
    for name in [
        "",
        ".",
        "a..b",
        "a b",
        "a/b",
        "*.test",
        "ñ.test",
        "a\0b",
        &"a".repeat(64),
    ] {
        assert!(Name::new(name).is_none(), "{name:?}");
    }
    let open = Connection::open("a b", 443);
    assert_eq!(open.err(), Some(Error::Invalid));
}

#[test]
fn tls_authorities_can_be_read() {
    let lines = authorities::ALL
        .0
        .lines()
        .filter(|line| !line.starts_with('#'));
    let mut count = 0;
    for line in lines {
        let subject = decode(line.split_once(' ').unwrap().0).unwrap();
        let keys: Vec<_> = authorities::ALL.keys(&subject).collect();
        assert!(!keys.is_empty(), "{line}");
        assert!(
            keys.iter().all(|key| PublicKey::read(key).is_some()),
            "{line}"
        );
        count += 1;
    }
    assert!(count > 50);
    assert_eq!(authorities::ALL.keys(b"").count(), 0);
}

fn start() -> Start {
    Start {
        random: [[7; 32], [8; 32], [9; 32]],
        now: NOW,
        authorities: trusted(),
    }
}

const MESSAGES: &[u8] = b"first\nsecond\n";

/// What both the recording and the test do. Returns what the server says, and how it ends.
fn talk(port: u16) -> (Vec<u8>, Result<(), Error>) {
    let connection = net::Connection::open("127.0.0.1", port).unwrap();
    let mut connection = match Connection::start(connection, "server.test", start()) {
        Ok(connection) => connection,
        Err(error) => return (Vec::new(), Err(error)),
    };
    connection.timeout_ms = 5000;
    connection.send(b"hello\n").unwrap();
    let mut received = Vec::new();
    let mut buffer = [0; 4];
    let end = loop {
        match connection.receive(&mut buffer) {
            Ok(0) => break Ok(()),
            Ok(count) => received.extend(&buffer[..count]),
            Err(error) => break Err(error),
        }
    };
    if end.is_ok() {
        assert_eq!(connection.receive(&mut buffer), Ok(0));
    }
    // If the server has asked for new keys, these are the second ones.
    let _ = connection.send(&[b'x'; 20_000]);
    (received, end)
}

/// What the server sends, and what it receives.
fn recording(text: &str) -> [Vec<u8>; 2] {
    let parts: Vec<_> = text.lines().map(from_hex).collect();
    parts.try_into().unwrap()
}

/// Sends what was recorded, or something similar. Returns the same as `talk`, and what is received.
fn replay(sent: Vec<u8>) -> (Vec<u8>, Result<(), Error>, Vec<u8>) {
    replay_with(sent, talk)
}

fn replay_with(
    sent: Vec<u8>,
    talk: impl Fn(u16) -> (Vec<u8>, Result<(), Error>),
) -> (Vec<u8>, Result<(), Error>, Vec<u8>) {
    let (sender, receiver) = std::sync::mpsc::channel();
    let (port, server) = serve(move |mut peer| {
        // The other end may have already closed.
        let _ = peer.0.write_all(&sent);
        let _ = peer.0.shutdown(std::net::Shutdown::Write);
        let mut received = Vec::new();
        let _ = peer.0.read_to_end(&mut received);
        sender.send(received).unwrap();
    });
    let (messages, end) = talk(port);
    server.join().unwrap();
    (messages, end, receiver.recv().unwrap())
}

#[test]
fn tls_connections_are_as_those_of_openssl() {
    // The second server does not say goodbye.
    for (text, expected_end) in RECORDINGS.into_iter().zip([Ok(()), Err(Error::Lost)]) {
        let [sent, expected] = recording(text);
        let (messages, end, received) = replay(sent);
        assert_eq!((&messages[..], end), (MESSAGES, expected_end));
        assert!(received == expected);
    }
}

#[test]
fn tls_connections_that_somebody_changes_fail() {
    for (text, expected_end) in RECORDINGS.into_iter().zip([Ok(()), Err(Error::Lost)]) {
        let [sent, _] = recording(text);
        let harmless = std::sync::Mutex::new(Vec::new());
        // Among all of them, every byte.
        thread::scope(|scope| {
            for first in 0..8 {
                let (sent, harmless) = (&sent, &harmless);
                scope.spawn(move || {
                    for place in (first..sent.len()).step_by(8) {
                        let mut broken = sent.clone();
                        broken[place] ^= 1 << (place / 8 % 8);
                        let (messages, end, _) = replay(broken);
                        assert!(MESSAGES.starts_with(&messages), "{place}");
                        if messages == MESSAGES && end == expected_end {
                            harmless.lock().unwrap().push(place);
                        } else {
                            assert!(end.is_err(), "{place}");
                        }
                        // Cut: it must not look like the end.
                        let (messages, end, _) = replay(sent[..place].to_vec());
                        assert!(MESSAGES.starts_with(&messages), "{place}");
                        assert_eq!(end, Err(Error::Lost), "{place}");
                    }
                });
            }
        });
        // Those that the standard says not to look at: the old version, in the two records that are
        // not encrypted.
        let harmless = harmless.into_inner().unwrap();
        assert_eq!(harmless.len(), 2, "{harmless:?}");
    }
}

#[test]
fn tls_servers_that_refuse_give_an_error() {
    let answers: [(&[u8], Error); 6] = [
        // It does not know this version, or this kind of encryption.
        (b"\x15\x03\x03\0\x02\x02\x46", Error::Refused),
        (b"\x15\x03\x01\0\x02\x02\x28", Error::Refused),
        (b"", Error::Lost),
        (b"HTTP/1.1 400 Bad Request\r\n\r\n", Error::Lost),
        (b"\x16\x03\x03\xFF\xFF", Error::Lost),
        // Data before agreeing on anything.
        (b"\x17\x03\x03\0\x05hello", Error::Lost),
    ];
    for (answer, error) in answers {
        let (messages, end, _) = replay(answer.to_vec());
        assert_eq!((&messages[..], end), (&b""[..], Err(error)), "{answer:?}");
    }
}

/// Only for tls/make.py: saves a connection with a real server.
#[test]
#[ignore = "it needs a server: see tls/make.py"]
fn tls_record() {
    record(|port| talk(port).0);
}

/// Goes between a real server and the client, and saves what each one sends.
fn record(talk: fn(u16) -> Vec<u8>) {
    let server = std::env::var("PORT").unwrap().parse::<u16>().unwrap();
    let file = std::env::var("FILE").unwrap();
    let (port, relay) = serve(move |peer| {
        let server = TcpStream::connect(("127.0.0.1", server)).unwrap();
        let copy = |mut from: TcpStream, mut to: TcpStream| {
            thread::spawn(move || {
                let (mut all, mut buffer) = (Vec::new(), [0; 4096]);
                while let Ok(count @ 1..) = from.read(&mut buffer) {
                    all.extend(&buffer[..count]);
                    let _ = to.write_all(&buffer[..count]);
                }
                let _ = to.shutdown(std::net::Shutdown::Write);
                all
            })
        };
        let sent = copy(server.try_clone().unwrap(), peer.0.try_clone().unwrap());
        let received = copy(peer.0, server).join().unwrap();
        let sent = sent.join().unwrap();
        std::fs::write(file, format!("{}\n{}\n", to_hex(&sent), to_hex(&received))).unwrap();
    });
    assert_eq!(talk(port), MESSAGES);
    relay.join().unwrap();
}

/// Those of tls/make_older.py: what they trust, and what each of the two servers and the client send.
const OLDER: &str = include_str!("../tls/older.txt");

fn talk_older(port: u16, authorities: Authorities) -> (Vec<u8>, Result<(), Error>) {
    let connection = net::Connection::open("127.0.0.1", port).unwrap();
    let start = Start {
        authorities,
        ..start()
    };
    let mut connection = match Older::start(connection, "server.test", start) {
        Ok(connection) => connection,
        Err(error) => return (Vec::new(), Err(error)),
    };
    connection.timeout_ms = 5000;
    connection.send(b"hello\n").unwrap();
    let (mut received, mut buffer) = (Vec::new(), [0; 4]);
    loop {
        match connection.receive(&mut buffer) {
            Ok(0) => return (received, Ok(())),
            Ok(count) => received.extend(&buffer[..count]),
            Err(error) => return (received, Err(error)),
        }
    }
}

#[test]
fn older_connections_are_as_those_of_openssl() {
    let (authorities, recordings) = OLDER.split_once("\n\n").unwrap();
    for text in recordings.split("\n\n") {
        let talk = |port| talk_older(port, Authorities(authorities));
        let [sent, expected] = recording(text);
        let (messages, end, received) = replay_with(sent.clone(), talk);
        // They cut the connection without saying goodbye.
        assert_eq!((&messages[..], end), (MESSAGES, Err(Error::Lost)));
        assert!(received == expected);
        // To nobody else.
        let (_, end, _) = replay_with(sent.clone(), |port| talk_older(port, trusted()));
        assert_eq!(end, Err(Error::Untrusted));
        thread::scope(|scope| {
            for first in 0..8 {
                let sent = &sent;
                scope.spawn(move || {
                    for place in (first..sent.len()).step_by(8) {
                        let mut broken = sent.clone();
                        broken[place] ^= 1 << (place / 8 % 8);
                        let (messages, end, _) = replay_with(broken, talk);
                        assert!(end.is_err() && messages != MESSAGES, "{place}");
                        assert!(MESSAGES.starts_with(&messages), "{place}");
                        if place % 5 > 0 {
                            // Each connection takes up a port of the computer for a minute.
                            continue;
                        }
                        let (messages, end, _) = replay_with(sent[..place].to_vec(), talk);
                        assert!(
                            MESSAGES.starts_with(&messages) && messages != MESSAGES,
                            "{place}"
                        );
                        assert_eq!(end, Err(Error::Lost), "{place}");
                    }
                });
            }
        });
    }
}

/// Only for tls/make_older.py.
#[test]
#[ignore = "it needs a server: see tls/make_older.py"]
fn tls_record_older() {
    record(|port| {
        let authorities = std::env::var("AUTHORITIES").unwrap();
        talk_older(port, Authorities(authorities.leak())).0
    });
}

/// With a server of the internet: `SERVER=www.duckdns.org build/test-library --ignored older_with`.
#[test]
#[ignore = "it needs the internet"]
fn older_with_a_real_server() {
    let server = std::env::var("SERVER").unwrap();
    let connection = net::Connection::open(&server, 443).unwrap();
    let start = Start {
        authorities: authorities::ALL,
        ..start()
    };
    let mut connection = Older::start(connection, &server, start).unwrap();
    let request = format!("GET / HTTP/1.1\r\nHost: {server}\r\nConnection: close\r\n\r\n");
    connection.send(request.as_bytes()).unwrap();
    let mut buffer = [0; 12];
    connection.receive(&mut buffer).unwrap();
    assert!(buffer.starts_with(b"HTTP/1.1 "));
}
