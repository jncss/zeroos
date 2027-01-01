//! Asking web servers for things.

use super::*;
use http::Request;

/// Starts a server that expects exactly this, and answers. Returns the address, without the end.
fn answer(expected: String, answer: Vec<u8>, step: usize) -> (String, JoinHandle<()>) {
    let (port, server) = serve(move |mut peer| {
        peer.expect(expected.replace("PORT", &peer.port()).as_bytes());
        for part in answer.chunks(step) {
            peer.send(part);
            if step == 1 {
                thread::sleep(Duration::from_micros(200));
            }
        }
    });
    (format!("http://127.0.0.1:{port}"), server)
}

const GET: &str = "GET / HTTP/1.1\r\nHost: 127.0.0.1:PORT\r\nConnection: close\r\n\r\n";

#[test]
fn web_requests_are_as_the_protocol_says() {
    let (address, server) = answer(GET.into(), b"HTTP/1.1 204 No Content\r\n\r\n".into(), 99);
    assert_eq!(Request::get(&address).send().unwrap().status, 204);
    server.join().unwrap();

    let expected = "POST /a/b?c=%20 HTTP/1.1\r\nHost: 127.0.0.1:PORT\r\nConnection: close\r\n\
                    Content-Type: text/plain\r\nX-Key: 1 2\r\nContent-Length: 5\r\n\r\nhello";
    let reply = b"HTTP/1.1 201 Created\r\nLocation: /new\r\nContent-Length: 2\r\n\r\nokmore";
    let (address, server) = answer(expected.into(), reply.into(), 99);
    let address = format!("{address}/a/b?c=%20#part");
    let request = Request::post(&address, b"hello").header("Content-Type", "text/plain");
    let answer_ = request.header("X-Key", "1 2").send().unwrap();
    assert_eq!((answer_.status, &*answer_.text()), (201, "ok"));
    assert_eq!(answer_.header("location"), Some("/new"));
    assert_eq!(answer_.header("Other"), None);
    server.join().unwrap();

    let expected = "DELETE /?x HTTP/1.1\r\nHost: 127.0.0.1:PORT\r\nConnection: close\r\n\
                    Content-Length: 0\r\n\r\n";
    let (address, server) = answer(expected.into(), b"HTTP/1.0 404\r\n\r\nno".into(), 99);
    let address = format!("{address}?x");
    let answer_ = Request::new("DELETE", &address, b"").send().unwrap();
    assert_eq!((answer_.status, &*answer_.text()), (404, "no"));
    server.join().unwrap();
}

#[test]
fn web_answers_can_have_their_size_or_not() {
    let answers: [(&str, Result<&str, Error>); 15] = [
        ("HTTP/1.1 200 OK\r\n\r\nto the end", Ok("to the end")),
        ("HTTP/1.1 200 OK\nA:b\n\nlines", Ok("lines")),
        ("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n", Ok("")),
        (
            "HTTP/1.1 100 Continue\r\nA: b\r\n\r\nHTTP/1.1 200 OK\r\n\r\nx",
            Ok("x"),
        ),
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: Chunked\r\n\r\n5;a=b\r\nfirst\r\nB\r\n and second\r\n0\r\n\r\n",
            Ok("first and second"),
        ),
        ("", Err(Error::Lost)),
        ("SSH-2.0-OpenSSH\r\n\r\n", Err(Error::Lost)),
        ("HTTP/1.1 200 OK\r\n", Err(Error::Lost)),
        ("HTTP/1.1 OK\r\n\r\n", Err(Error::Lost)),
        ("HTTP/2 200 OK\r\n\r\n", Err(Error::Lost)),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nfour",
            Err(Error::Lost),
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: x\r\n\r\nfour",
            Err(Error::Lost),
        ),
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nfirst\r\n",
            Err(Error::Lost),
        ),
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nfirst\r\n0\r\n\r\n",
            Err(Error::Lost),
        ),
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nFFFFFFFFFFFFFFFFF\r\nfirst",
            Err(Error::Lost),
        ),
    ];
    for (text, expected) in answers {
        for step in [1, 7, 1000] {
            let (address, server) = answer(GET.into(), text.into(), step);
            let result = Request::get(&address).send().map(|answer| answer.content);
            assert_eq!(result, expected.map(|text| text.into()), "{text:?}");
            // The server may find that it is already closed.
            let _ = server.join();
        }
    }
    // What does not end would fill the memory.
    let endless = ["HTTP/1.1 200 OK\r\nA: ".to_owned() + &"a".repeat(20_000), {
        "HTTP/1.1 200 OK\r\n".to_owned() + &"A: b\r\n".repeat(300)
    }];
    for text in endless {
        let (address, server) = answer(GET.into(), text.into(), 9999);
        assert_eq!(Request::get(&address).send().err(), Some(Error::Lost));
        let _ = server.join();
    }
}

#[test]
fn web_requests_that_are_wrong_are_not_sent() {
    for address in [
        "",
        "example.com",
        "ftp://example.com/",
        "http://",
        "http:///a",
        "http://a:b/",
        "http://a:70000/",
        "http://me:secret@a/",
        "http://a/b c",
        "http://a/\r\nX: y",
        "http://a/ñ",
        "https://a b/",
        "https://a_/é",
    ] {
        assert_eq!(
            Request::get(address).send().err(),
            Some(Error::Invalid),
            "{address:?}"
        );
    }
    let request = || Request::get("http://127.0.0.1:1/");
    for (name, value) in [
        ("", "a"),
        ("a b", "c"),
        ("a:", "b"),
        ("a", "b\r\nc: d"),
        ("a", "b\nc"),
    ] {
        assert_eq!(
            request().header(name, value).send().err(),
            Some(Error::Invalid)
        );
    }
    assert_eq!(request().send().err(), Some(Error::Refused));
    let wrong = Request::new("GET /", "http://127.0.0.1:1/", b"");
    assert_eq!(wrong.send().err(), Some(Error::Invalid));
}
