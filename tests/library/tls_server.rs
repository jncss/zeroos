//! What servers of encrypted connections need, compared with other implementations: see tls/make_p256.py.

use super::*;
use std::rc::Rc;
use tls::{
    Start,
    authorities::Authorities,
    certificate::{self, Certificate, Name},
    issuer::Authority,
    p256::{PrivateKey, signature_to_der},
    server::Session,
    signature::{PublicKey, Scheme},
};
use tls_tests::{NOW, from_hex};

#[test]
fn p256_keys_give_the_same_as_others() {
    for line in include_str!("../tls/p256.txt").lines() {
        let data: Vec<_> = line.split(' ').map(from_hex).collect();
        let [secret, public, content, signature, other, shared] = &data[..] else {
            panic!("{line}");
        };
        let key = PrivateKey::from_bytes(secret[..].try_into().unwrap()).unwrap();
        assert_eq!(key.to_bytes()[..], secret[..]);
        assert_eq!(key.public_key()[..], public[..], "{line}");
        let (first, second) = content.split_at(7);
        let own = key.sign(&[first, second]);
        assert_eq!(own[..], signature[..], "{line}");
        let other: [u8; 65] = other[..].try_into().unwrap();
        assert_eq!(key.shared_key(&other).unwrap()[..], shared[..], "{line}");
        let verifier = PublicKey::P256(&public[1..]);
        let scheme = Scheme::Ecdsa(tls::hash::Hash::Sha256);
        assert!(verifier.verify(scheme, &[content], &signature_to_der(&own)));
        // Points that are not in the curve.
        for place in [0, 1, 32, 33, 64] {
            let mut broken = other;
            broken[place] ^= 1;
            assert!(key.shared_key(&broken).is_none(), "{line}");
        }
    }
    let order = "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551";
    for wrong in [&"00".repeat(32), order, &"ff".repeat(32)] {
        let bytes = from_hex(wrong)[..].try_into().unwrap();
        assert!(PrivateKey::from_bytes(&bytes).is_none(), "{wrong}");
    }
    let key = PrivateKey::from_bytes(&[1; 32]).unwrap();
    assert!(key.shared_key(&[0; 65]).is_none());
    let mut zero = [0; 65];
    zero[0] = 4;
    assert!(key.shared_key(&zero).is_none());
}

fn key(byte: u8) -> PrivateKey {
    PrivateKey::from_bytes(&[byte; 32]).unwrap()
}

fn authority() -> Authority {
    Authority::new(key(1), "Home (test)", &["local", "home.arpa"], NOW)
}

/// As those of `authorities.txt`.
fn trusted(authority: &Authority) -> Authorities {
    let own = Certificate::read(authority.certificate()).unwrap();
    let encode = |data: &[u8]| {
        let letters = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut text = String::new();
        for three in data.chunks(3) {
            let all = [0, 1, 2].map(|i| u32::from(three.get(i).copied().unwrap_or(0)));
            let bits = all[0] << 16 | all[1] << 8 | all[2];
            for place in 0..=three.len() {
                text.push(letters[(bits >> (18 - 6 * place) & 63) as usize].into());
            }
        }
        text
    };
    let line = format!("{} {}", encode(own.subject), encode(own.key));
    Authorities(line.leak())
}

#[test]
fn authorities_only_give_certificates_for_their_names() {
    let authority = authority();
    let names = [
        "home.local",
        "a.b.home.arpa",
        "bank.com",
        "local.com",
        "xlocal",
    ];
    let identity = authority.issue(key(2), &names, NOW).unwrap();
    let chain: Vec<_> = identity.chain().iter().map(|one| &one[..]).collect();
    let is_right = |name: &str, now: u64| {
        let name = Name::new(name).unwrap();
        certificate::check(&chain, &name, now, trusted(&authority)).is_some()
    };
    for name in names {
        assert!(identity.is_for(name));
        assert!(is_right(name, NOW), "it is signed: {name}");
        // As whoever trusts it has to see it: see `tls/check.py` too.
        let own = Certificate::read(authority.certificate()).unwrap();
        let can = own.can_sign(&Name::new(name).unwrap(), NOW, 0);
        assert_eq!(
            can,
            Some(!["bank.com", "local.com", "xlocal"].contains(&name))
        );
    }
    let own = Certificate::read(authority.certificate()).unwrap();
    assert_eq!(
        own.can_sign(&Name::new("192.168.1.1").unwrap(), NOW, 0),
        Some(false)
    );
    assert_eq!(
        own.can_sign(&Name::new("a.local").unwrap(), NOW, 1),
        Some(false)
    );
    assert!(!identity.is_for("other.local"));
    let day = 86_400;
    assert_eq!(identity.valid(), [NOW - day, NOW + 365 * day]);
    assert!(!is_right("home.local", NOW + 366 * day));
    // Never for longer than the authority.
    let late = authority.issue(key(2), &names, NOW + 3_600 * day).unwrap();
    assert_eq!(late.valid()[1], NOW + 3_650 * day);

    let certificate = authority.certificate().to_vec();
    assert!(Authority::from_parts(key(2), certificate.clone()).is_none());
    assert!(Authority::from_parts(key(1), certificate[1..].to_vec()).is_none());
    let same = Authority::from_parts(key(1), certificate.clone()).unwrap();
    assert!(same.certificate() == certificate && same.key().to_bytes() == [1; 32]);
}

fn session(names: &[&[&str]]) -> Session {
    let authority = authority();
    let identities = names.iter().zip(2..);
    let identities = identities.map(|(names, number)| {
        let identity = authority.issue(key(number), names, NOW);
        Rc::new(identity.unwrap())
    });
    Session::new(identities.collect(), [[5; 32], [6; 32]])
}

/// Attends to one that comes: gives back what it says, and ends when it does. The network gives `size` bytes each
/// time. Returns the name that was asked for.
fn attend(mut peer: TcpStream, mut session: Session, size: usize) -> Result<String, Error> {
    let mut buffer = vec![0; size];
    loop {
        let count = peer.read(&mut buffer).unwrap_or(0);
        let result = session.receive(&buffer[..count]);
        if let Ok(data) = &result {
            session.send(data);
        }
        if session.is_ended() {
            session.close();
        }
        let _ = peer.write_all(&std::mem::take(&mut session.outgoing));
        result?;
        if session.is_ended() {
            return Ok(session.name().into());
        }
        if count == 0 {
            return Err(Error::Timeout);
        }
    }
}

#[test]
fn encrypted_servers_and_clients_understand_each_other() {
    let names: [&[&str]; 2] = [&["one.local"], &["two.local", "three.local"]];
    for (name, size, is_right) in [
        ("one.local", 20_000, true),
        ("two.local", 1, true),
        ("THREE.local", 7, true),
        // It is given the first one, which is not its own.
        ("four.local", 20_000, false),
    ] {
        let (sender, receiver) = std::sync::mpsc::channel();
        let (port, server) = serve(move |peer| {
            sender.send(attend(peer.0, session(&names), size)).unwrap();
        });
        let connection = net::Connection::open("127.0.0.1", port).unwrap();
        let start = Start {
            random: [[7; 32], [8; 32], [9; 32]],
            now: NOW,
            authorities: trusted(&authority()),
        };
        let connection = tls::Connection::start(connection, name, start);
        if !is_right {
            assert_eq!(connection.err(), Some(Error::Untrusted));
            server.join().unwrap();
            // It has left without saying anything else.
            assert_eq!(receiver.recv().unwrap(), Ok(name.into()));
            continue;
        }
        let mut connection = connection.unwrap();
        connection.timeout_ms = 5_000;
        for round in 0..20 {
            let data = vec![round; 1 + usize::from(round) * 1_000];
            connection.send(&data).unwrap();
            let mut received = vec![0; data.len()];
            let mut done = 0;
            while done < data.len() {
                done += connection.receive(&mut received[done..]).unwrap();
            }
            assert_eq!(received, data);
            connection.renew_writing().unwrap();
        }
        drop(connection);
        server.join().unwrap();
        assert_eq!(receiver.recv().unwrap(), Ok(name.to_lowercase()));
    }
}

/// A whole conversation, as it came from the client.
fn recorded() -> Vec<Vec<u8>> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let (port, server) = serve(move |mut peer| {
        let mut session = session(&[&["one.local"]]);
        let mut all = Vec::new();
        while !session.is_ended() {
            let mut buffer = [0; 20_000];
            let count = peer.0.read(&mut buffer).unwrap();
            session.receive(&buffer[..count]).unwrap();
            peer.0
                .write_all(&std::mem::take(&mut session.outgoing))
                .unwrap();
            all.push(buffer[..count].to_vec());
        }
        sender.send(all).unwrap();
    });
    let connection = net::Connection::open("127.0.0.1", port).unwrap();
    let start = Start {
        random: [[7; 32], [8; 32], [9; 32]],
        now: NOW,
        authorities: trusted(&authority()),
    };
    let mut connection = tls::Connection::start(connection, "one.local", start).unwrap();
    connection.send(b"hello").unwrap();
    drop(connection);
    server.join().unwrap();
    receiver.recv().unwrap()
}

#[test]
fn encrypted_servers_notice_any_change() {
    let sent = recorded().concat();
    let hear = |data: &[u8]| {
        let mut session = session(&[&["one.local"]]);
        let result = session.receive(data);
        (result, session.is_ended(), session)
    };
    let (result, is_ended, _) = hear(&sent);
    assert!(is_ended && result == Ok(b"hello".to_vec()));
    let mut harmless = Vec::new();
    for place in 0..sent.len() {
        let mut broken = sent.clone();
        broken[place] ^= 1 << (place % 8);
        match hear(&broken) {
            (Ok(data), is_ended, mut session) => {
                // It waits for something that does not come, or it is one that is not looked at.
                if is_ended {
                    assert_eq!(data, b"hello");
                    harmless.push(place);
                } else {
                    assert!(data.is_empty() || data == b"hello", "{place}");
                }
                session.send(b"x");
            }
            (Err(_), _, mut session) => {
                session.outgoing.clear();
                session.send(b"secret");
                session.close();
                assert!(
                    session.outgoing.is_empty() && !session.is_ready(),
                    "{place}"
                );
                assert_eq!(session.receive(&sent), Err(Error::Lost));
            }
        }
        let (result, is_ended, _) = hear(&sent[..place]);
        assert!(!is_ended && result.is_ok(), "{place}");
    }
    // The old version, in the two records that are not encrypted.
    assert_eq!(harmless.len(), 2, "{harmless:?}");
    for (data, reason) in [
        // The version before, without anything else: what old programs send.
        (&b"\x16\x03\x01\0\x2D\x01\0\0\x29\x03\x03________________________________\0\0\x02\x13\x03\x01\0"[..], 70),
        (b"GET / HTTP/1.1\r\n\r\n", 50),
        (b"\x17\x03\x03\0\x01x", 10),
        (b"\x16\x03\x03\0\0", 50),
        (b"\x16\x03\x03\xFF\xFF", 50),
    ] {
        let (result, _, session) = hear(data);
        assert!(result.is_err());
        assert_eq!(session.outgoing, [21, 3, 3, 0, 2, 2, reason], "{data:?}");
    }
    let mut nobody = Session::new(Vec::new(), [[5; 32], [6; 32]]);
    assert_eq!(nobody.receive(&sent), Err(Error::Refused));
}

/// Only for tls/check.py: a server for other programs, and the files that they need.
#[test]
#[ignore = "it is for other programs: see tls/check.py"]
fn encrypted_server() {
    let directory = std::env::var("DIRECTORY").unwrap();
    // As it is for the other programs.
    let now = std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .unwrap()
        .as_secs();
    let authority = Authority::new(key(1), "Home (test)", &["local", "home.arpa"], now);
    let write =
        |name: &str, data: &[u8]| std::fs::write(format!("{directory}/{name}"), data).unwrap();
    write("authority.der", authority.certificate());
    write(
        "request.der",
        &tls::issuer::request(&key(3), &["a.example", "*.b.example"]),
    );
    for (name, names) in [
        ("good", ["home.local", "x.home.arpa"]),
        ("bad", ["bank.com", "local.com"]),
    ] {
        let identity = authority.issue(key(2), &names, now).unwrap();
        write(&format!("{name}.der"), &identity.chain()[0]);
    }
    let identities: Vec<_> = [&["home.local", "x.home.arpa"][..], &["bank.com"]]
        .map(|names| Rc::new(authority.issue(key(2), names, now).unwrap()))
        .into_iter()
        .collect();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    write("port", port.to_string().as_bytes());
    for peer in listener.incoming() {
        let mut peer = peer.unwrap();
        let identities = identities.iter().map(Rc::clone).collect();
        let mut session = Session::new(identities, [[5; 32], [6; 32]]);
        let (mut all, mut buffer) = (Vec::new(), [0; 20_000]);
        // One at a time.
        while let Ok(count @ 1..) = peer.read(&mut buffer) {
            let result = session.receive(&buffer[..count]);
            all.extend(result.iter().flatten());
            if all.ends_with(b"\r\n\r\n") {
                session.send(format!("HTTP/1.1 200 OK\r\n\r\n{}\n", session.name()).as_bytes());
                session.send(&[b'x'; 100_000]);
                session.close();
            }
            let _ = peer.write_all(&std::mem::take(&mut session.outgoing));
            if result.is_err() || !all.is_empty() && !session.is_ready() {
                break;
            }
        }
    }
}
