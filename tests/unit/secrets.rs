//! Hashes and keys, with the examples of the standards, and what the computer sends to the board.

use crate::{
    admin::agreement::Pair,
    crypto,
    update::{self, Action, from_hex, to_hex},
};

#[test]
fn hashes_are_those_of_the_standards() {
    let sha256 = |parts: &[&[u8]]| to_hex(&crypto::sha256(parts));
    // FIPS 180-4.
    let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let million = "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0";
    assert_eq!(sha256(&[]), empty);
    assert_eq!(sha256(&[b"abc"]), abc);
    assert_eq!(sha256(&[b"a", b"", b"bc"]), abc);
    assert_eq!(sha256(&[&vec![b'a'; 1_000_000]]), million);
    // RFC 4231 and RFC 2202, second case.
    let question = b"what do ya want for nothing?";
    let expected = "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843";
    assert_eq!(to_hex(&crypto::hmac_sha256(b"Jefe", &[question])), expected);
    let expected = "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79";
    assert_eq!(to_hex(&crypto::hmac_sha1(b"Jefe", question)), expected);
}

#[test]
fn hashes_do_not_depend_on_the_pieces() {
    let data = crate::Random::new(1).bytes(300);
    for size in 0..data.len() {
        let whole = crypto::sha256(&[&data[..size]]);
        let half = size / 3;
        assert_eq!(crypto::sha256(&[&data[..half], &data[half..size]]), whole);
    }
}

#[test]
fn keys_are_those_of_the_standards() {
    // IEEE 802.11i, annex H.4: the key of a Wi-Fi network.
    let expected = "f42c6fc52df0ebef9ebb4b90b38a5f902e83fe1b135a70e23aed762e9710a12e";
    assert_eq!(
        to_hex(&crypto::password_key(b"password", b"IEEE")),
        expected
    );
    let once = "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b";
    let many = "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a";
    assert_eq!(to_hex(&crypto::slow_key(b"password", b"salt", 1)), once);
    assert_eq!(to_hex(&crypto::slow_key(b"password", b"salt", 4096)), many);
    // RFC 3394, 4.1: the key that the router sends wrapped.
    let key: [u8; 16] = core::array::from_fn(|i| i as u8);
    let wrapped = from_hex::<24>(b"1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5").unwrap();
    let unwrapped = crypto::unwrap_keys(&key, &wrapped).unwrap();
    assert_eq!(to_hex(&unwrapped), "00112233445566778899aabbccddeeff");
    for index in 0..wrapped.len() {
        let mut changed = wrapped;
        changed[index] ^= 1;
        assert_eq!(crypto::unwrap_keys(&key, &changed), None);
    }
}

#[test]
fn signatures_are_only_for_one_thing() {
    let (key, number) = ("0123456789abcdef", [7; 16]);
    let signature = update::sign(key, Action::Start("web"), &number, b"content");
    let is_signed = |key, action, number: &_, content: &[u8]| {
        update::is_signed(key, action, number, content, &signature)
    };
    assert!(is_signed(key, Action::Start("web"), &number, b"content"));
    assert!(!is_signed(key, Action::Stop("web"), &number, b"content"));
    assert!(!is_signed(key, Action::Start("we"), &number, b"content"));
    assert!(!is_signed(key, Action::Start("web"), &[8; 16], b"content"));
    assert!(!is_signed(key, Action::Start("web"), &number, b"contents"));
    assert!(!is_signed(
        "0123456789abcdeF",
        Action::Start("web"),
        &number,
        b"content"
    ));
}

#[test]
fn encrypted_settings_come_back() {
    for size in [0, 1, 31, 32, 33, 1000] {
        let content = crate::Random::new(2).bytes(size);
        let encrypted = update::encrypt("key", &content);
        assert_eq!(update::decrypt("key", &encrypted), content);
        assert!(size < 16 || !encrypted.windows(size).any(|part| part == content));
        assert!(size < 16 || update::decrypt("another", &encrypted) != content);
    }
    assert!(update::decrypt("key", b"short").is_empty());
}

#[test]
fn projects_arrive_as_they_were() {
    let files: [(&str, &[u8]); 4] = [
        ("main.lua", b"print 'x'\n"),
        ("parts/a b.lua", b""),
        ("parts/more/\u{e0}.bin", b"\n\0 12 x\n"),
        ("page.html", b"<p>"),
    ];
    let packed = update::pack(files);
    assert_eq!(update::unpack(&packed).unwrap(), files);
    // Cut anywhere, it is either wrong or has fewer files, which is for the signature to tell.
    for end in 0..packed.len() {
        if let Ok(some) = update::unpack(&packed[..end]) {
            assert!(files.starts_with(&some) && some.len() < files.len());
        }
    }
    let error = |paths: &[&str]| {
        let paths = paths.iter().map(|&path| (path, &b"x"[..]));
        update::unpack(&update::pack(paths)).unwrap_err()
    };
    assert_eq!(
        error(&["other.lua", "parts/main.lua"]),
        "main.lua is missing"
    );
    assert_eq!(error(&["main.lua", "A.lua", "a.LUA"]), "a.LUA: it is twice");
    for path in [
        "",
        "/x",
        "../x",
        "a/../x",
        "a//x",
        "a/",
        ".git/x",
        "a\\x",
        "a\tx",
        "1/2/3/4/5/6/7/8/9",
    ] {
        assert!(
            error(&["main.lua", path]).contains("not a valid name"),
            "{path}"
        );
    }
    let many: Vec<String> = (0..300).map(|i| format!("{i}.lua")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    assert!(error(&many).contains("more than 256"));
    // Sizes that do not fit anywhere.
    for packed in [
        &b"99999999999999999999999 main.lua\nx"[..],
        b"18446744073709551615 main.lua\nx",
        b"-1 main.lua\n",
    ] {
        assert!(update::unpack(packed).is_err());
    }
}

#[test]
fn names_of_programs_cannot_leave_their_directory() {
    assert!(update::is_program("web.elf") && update::is_program("a_B-9.elf"));
    assert!(update::is_example("web.rs") && !update::is_program("web.rs"));
    let long = format!("{}.elf", "a".repeat(33));
    for name in [
        "",
        ".elf",
        "web",
        "../web.elf",
        "a/b.elf",
        "a b.elf",
        "à.elf",
        &long,
    ] {
        assert!(!update::is_program(name), "{name}");
    }
    assert_eq!(from_hex::<2>(b"0aFF"), Some([10, 255]));
    for text in ["0a", "0aff00", "0afg", "0af", ""] {
        assert_eq!(from_hex::<2>(text.as_bytes()), None, "{text}");
    }
}

/// What the code of the page (`src/admin/app`) gives with the same numbers.
#[test]
fn signing_in_gives_the_same_as_the_page() {
    let board = Pair::new([0x11; 32]);
    let browser = Pair::new([0x22; 32]);
    let agree = |password_key, user, nonce: [u8; 24]| {
        let agreement = board.agree(&password_key, user, &nonce, &browser.public);
        let agreement = agreement.unwrap();
        [
            agreement.browser_proof,
            agreement.board_proof,
            agreement.signing_key,
            agreement.encryption_key,
        ]
        .map(|key| to_hex(&key))
    };
    let expected = [
        "956ff7dc6f43bae63e9d2df7f63e80a786b41dd88e83d90de4f9ebcca1064930",
        "058cc75367f27da63a47877df3549a5d6ae69688c13479eb0b870dc95befb070",
        "ff0036a611f27c04282d701c004ef28afab2208219be451ffea6d3a0e096e912",
        "5211bbae57ad2cbfafd1bb9707d469c3d8b95dd3c4a6004e648797b0550a1216",
    ];
    assert_eq!(agree([0x44; 32], "me", [0x33; 24]), expected);
    // Another password, another number from the board, or another user.
    for others in [
        agree([0x45; 32], "me", [0x33; 24]),
        agree([0x44; 32], "me", [0x34; 24]),
    ] {
        assert!(others.iter().zip(expected).all(|(other, one)| other != one));
    }
    assert_ne!(agree([0x44; 32], "you", [0x33; 24])[0], expected[0]);
    // With this key, anybody would know what comes out.
    let agreement = board.agree(&[0x44; 32], "me", &[0x33; 24], &[0; 32]);
    assert!(agreement.is_none());
}
