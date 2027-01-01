//! The pieces of cryptography, compared with other implementations: see crypto/make.py.

use super::{crypto::*, tls_tests::from_hex};

#[test]
fn crypto_gives_the_same_as_others() {
    let mut count = 0;
    for line in include_str!("../crypto/vectors.txt").lines() {
        let (kind, rest) = line.split_once(' ').unwrap();
        let data: Vec<_> = rest.split(' ').map(from_hex).collect();
        let is_right = match kind {
            "ed25519" => check_signature(&data),
            "poly1305" => poly1305(data[0][..].try_into().unwrap(), &data[1])[..] == data[2],
            "chacha20" => {
                let (key, nonce) = (&data[0][..], &data[1][..]);
                let mut content = data[3].clone();
                let (key, nonce) = (key.try_into().unwrap(), nonce.try_into().unwrap());
                chacha20(key, nonce, data[2][0].into(), &mut content);
                content == data[4]
            }
            "counter" => (1..70).all(|size| {
                let (key, first) = (&data[0][..], &data[1][..]);
                let mut cipher =
                    Aes128Counter::new(key.try_into().unwrap(), first.try_into().unwrap());
                let mut content = data[2].clone();
                content.chunks_mut(size).for_each(|part| cipher.apply(part));
                content == data[3]
            }),
            "ml-kem" => {
                let chance = data[1][..].try_into().unwrap();
                let (message, key) = ml_kem::encapsulate(&data[0], chance).unwrap();
                message[..] == data[2] && key[..] == data[3]
            }
            _ => false,
        };
        assert!(is_right, "{line}");
        count += 1;
    }
    assert_eq!(count, 40);
}

fn check_signature(data: &[Vec<u8>]) -> bool {
    let key = ed25519::Key::new(data[0][..].try_into().unwrap());
    let signature = key.sign(&data[2]);
    let public = key.public();
    assert!(ed25519::verify(&public, &data[2], &signature));
    for i in 0..64 {
        let mut broken = signature;
        broken[i] ^= 1 << (i % 8);
        assert!(!ed25519::verify(&public, &data[2], &broken));
    }
    let mut other = public;
    other[3] ^= 1;
    assert!(!ed25519::verify(&other, &data[2], &signature));
    assert!(!ed25519::verify(&public, b"another message", &signature));
    public[..] == data[1] && signature[..] == data[3]
}

#[test]
fn crypto_does_not_take_what_is_not_right() {
    // The same signature with the order added to its number.
    let key = ed25519::Key::new(&[7; 32]);
    let mut signature = key.sign(b"text");
    let order = from_hex("edd3f55c1a631258d69cf7a2def9de1400000000000000000000000000000010");
    let mut carry = 0;
    for (byte, more) in signature[32..].iter_mut().zip(order) {
        let sum = u16::from(*byte) + u16::from(more) + carry;
        (*byte, carry) = (sum as u8, sum >> 8);
    }
    assert!(!ed25519::verify(&key.public(), b"text", &signature));
    // Numbers that are too large, or that are not those of a point.
    let (mut large, mut two) = ([0xFF; 32], [0; 32]);
    assert!(!ed25519::verify(&large, b"text", &signature));
    large[31] = 0x7F;
    assert!(!ed25519::verify(&large, b"text", &signature));
    two[0] = 2;
    assert!(!ed25519::verify(&two, b"text", &signature));

    let text = include_str!("../crypto/vectors.txt");
    let line = text.lines().find_map(|line| line.strip_prefix("ml-kem "));
    let public = from_hex(line.unwrap().split(' ').next().unwrap());
    assert!(ml_kem::encapsulate(&public, &[1; 32]).is_some());
    assert!(ml_kem::encapsulate(&public[1..], &[1; 32]).is_none());
    // 3329 in the last number.
    let mut large = public;
    large[1150] = large[1150] & 0xF | 0x10;
    large[1151] = 0xD0;
    assert!(ml_kem::encapsulate(&large, &[1; 32]).is_none());
}
