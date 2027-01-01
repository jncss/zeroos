//! Servers with many clients at once, some of them slow or rude.

use super::*;
use net::{LAST_PORT, WAITS};
use server::{Client, Event, Server};
use web::Answer;

fn connect(port: u16) -> Peer {
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let limit = Some(Duration::from_secs(10));
    stream.set_read_timeout(limit).unwrap();
    Peer(stream)
}

/// Starts a server with these many clients. They are in the order in which they have connected.
fn open(count: usize) -> (Server, Vec<(Client, Peer)>) {
    let mut server = Server::open(1).unwrap();
    let port = LAST_PORT.get();
    let clients = (0..count).map(|_| {
        let peer = connect(port);
        match server.next(5_000).unwrap() {
            Some(Event::Connected(client)) => (client, peer),
            other => panic!("{other:?}"),
        }
    });
    let clients = clients.collect();
    (server, clients)
}

/// What a client sends until it is this long, when the others do not do anything.
fn receive(server: &mut Server, from: Client, size: usize) -> Vec<u8> {
    let mut all = Vec::new();
    while all.len() < size {
        match server.next(5_000).unwrap() {
            Some(Event::Received(client, data)) if client == from => all.extend(data),
            other => panic!("{other:?}"),
        }
    }
    all
}

#[test]
fn a_server_attends_to_many_clients_at_once() {
    let (mut server, mut clients) = open(20);
    let names: Vec<Client> = clients.iter().map(|(client, _)| *client).collect();
    assert_eq!(server.clients(), names);
    assert_eq!(server.address(names[3]), Some([127, 0, 0, 1].into()));
    for (from, number) in names.iter().zip(0..) {
        clients[number].1.send(format!("I am {number}").as_bytes());
        let size = format!("I am {number}").len();
        let text = receive(&mut server, *from, size);
        for &client in &names {
            server.send(client, &text);
        }
        for (_, peer) in &mut clients {
            peer.expect(&text);
        }
    }
    // Without anything to do, it sleeps.
    let waits = WAITS.get();
    let start = Instant::now();
    assert_eq!(server.next(300).unwrap(), None);
    assert!(start.elapsed() >= Duration::from_millis(300) && WAITS.get() - waits <= 3);

    // One leaves, and another one is asked to.
    drop(clients.remove(0));
    assert_eq!(server.next(5_000).unwrap(), Some(Event::Left(names[0])));
    server.send(names[1], "goodbye");
    server.disconnect(names[1]);
    clients[0].1.expect(b"goodbye");
    clients[0].1.expect_end();
    assert_eq!(server.next(100).unwrap(), None);
    assert_eq!(server.clients(), names[2..]);
    // There is nobody there any more.
    server.send(names[0], "hello?");
    server.disconnect(names[0]);
    assert_eq!(server.address(names[0]), None);
}

#[test]
fn a_client_that_does_not_read_does_not_hold_up_the_others() {
    let (mut server, mut clients) = open(2);
    let (slow, quick) = (clients[0].0, clients[1].0);
    let piece = [7; 64 << 10];
    let mut sent = 0;
    // The computer itself keeps some megabytes.
    while server.clients().len() == 2 {
        server.send(slow, piece);
        sent += piece.len();
        assert!(sent < 100 << 20, "it keeps everything");
        server.send(quick, "still here");
        clients[1].1.expect(b"still here");
    }
    assert_eq!(server.next(5_000).unwrap(), Some(Event::Left(slow)));
    assert_eq!(server.clients(), [quick]);
}

#[test]
fn a_client_that_reads_gets_everything_even_if_it_stops_sending() {
    let (mut server, clients) = open(1);
    let (client, mut peer) = clients.into_iter().next().unwrap();
    // More than what can be waiting, at once.
    let content: Vec<u8> = (0..20_000_000_u32).map(|n| (n * 7 >> 4) as u8).collect();
    server.send(client, &content);
    peer.0.shutdown(std::net::Shutdown::Write).unwrap();
    assert_eq!(server.next(5_000).unwrap(), Some(Event::Left(client)));
    assert!(server.clients().is_empty());
    let reader = thread::spawn(move || {
        let mut all = Vec::new();
        peer.0.read_to_end(&mut all).unwrap();
        all
    });
    while !reader.is_finished() {
        assert_eq!(server.next(50).unwrap(), None);
    }
    assert!(reader.join().unwrap() == content);

    // But nobody waits forever for one that does not.
    let (mut server, clients) = open(1);
    server.send(clients[0].0, &content);
    server.disconnect(clients[0].0);
    assert_eq!(server.next(50).unwrap(), None);
    skip(10_001);
    assert_eq!(server.next(50).unwrap(), None);
    let waits = WAITS.get();
    assert_eq!(server.next(50).unwrap(), None);
    assert!(WAITS.get() - waits <= 2, "it is still waiting for it");
}

#[test]
fn the_web_server_attends_to_others_during_a_slow_visit() {
    let mut server = web::Server::open(1).unwrap();
    let port = LAST_PORT.get();
    let large = "x".repeat(20_000_000);
    let mut attend = |wait_ms| {
        server.attend(wait_ms, |request| match request.path {
            "/large" => Answer::page(large.clone()),
            path => Answer::text("200 OK", path),
        })
    };
    // One that only connects, another one that asks slowly, and one that does not read.
    let _silent = connect(port);
    let (mut slow, mut lazy) = (connect(port), connect(port));
    slow.send(b"GET /slow HT");
    lazy.send(b"GET /large HTTP/1.1\r\n\r\n");
    for _ in 0..6 {
        attend(100).unwrap();
    }
    let visit = move || {
        let mut quick = connect(port);
        quick.send(b"GET /quick HTTP/1.1\r\n\r\n");
        let mut answer = String::new();
        quick.0.read_to_string(&mut answer).unwrap();
        answer
    };
    let start = Instant::now();
    let quick = thread::spawn(visit);
    while !quick.is_finished() {
        attend(20).unwrap();
    }
    let answer = quick.join().unwrap();
    assert!(answer.starts_with("HTTP/1.1 200 OK\r\n") && answer.ends_with("\r\n\r\n/quick"));
    assert!(start.elapsed() < Duration::from_secs(2));
    slow.send(b"TP/1.1\r\n\r\n");
    attend(1_000).unwrap();
    let mut answer = String::new();
    slow.0.read_to_string(&mut answer).unwrap();
    assert!(answer.ends_with("/slow"));
    // It gets all of it if it starts to read.
    let reader = thread::spawn(move || {
        let mut all = Vec::new();
        lazy.0.read_to_end(&mut all).unwrap();
        all
    });
    while !reader.is_finished() {
        attend(20).unwrap();
    }
    assert!(reader.join().unwrap().len() > 20_000_000);
    // The one that says nothing has to go, without having been waited for longer than that.
    skip(10_001);
    attend(5_000).unwrap();
    let waits = WAITS.get();
    attend(100).unwrap();
    assert_eq!(WAITS.get() - waits, 1);
}
