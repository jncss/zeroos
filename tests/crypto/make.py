#!/usr/bin/env python3
"""Makes again vectors.txt, which the tests of `programs::crypto` use:

    python3 tests/crypto/make.py

It has what the "cryptography" package of Python, which uses OpenSSL, gives for each part. ML-KEM takes chance
by itself there, so that part is done here, step by step as in FIPS 203, and OpenSSL checks it.
"""

import hashlib
import os
import pathlib

from cryptography.hazmat.primitives import poly1305, serialization as s
from cryptography.hazmat.primitives.asymmetric import ed25519, mlkem
from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes

RAW = s.Encoding.Raw, s.PublicFormat.Raw
Q = 3329


def bits(data):
    return [byte >> i & 1 for byte in data for i in range(8)]


def pack(numbers, size):
    all_bits = [number >> i & 1 for number in numbers for i in range(size)]
    return bytes(sum(bit << i for i, bit in enumerate(all_bits[j:j + 8])) for j in range(0, len(all_bits), 8))


def unpack(data, size):
    all_bits = bits(data)
    return [sum(bit << i for i, bit in enumerate(all_bits[j:j + size])) for j in range(0, len(all_bits), size)]


def reverse(i):
    return int(f"{i:07b}"[::-1], 2)


def ntt(f):
    # By its definition, instead of the fast way: what is left after dividing by each factor.
    result = []
    for i in range(128):
        root = pow(17, 2 * reverse(i) + 1, Q)
        result += [sum(f[2 * j + k] * pow(root, j, Q) for j in range(128)) % Q for k in (0, 1)]
    return result


def product(f, g):
    """Modulo x^256 + 1."""
    result = [0] * 256
    for i, a in enumerate(f):
        for j, b in enumerate(g):
            place, sign = (i + j, 1) if i + j < 256 else (i + j - 256, -1)
            result[place] = (result[place] + sign * a * b) % Q
    return result


def undo_ntt(f):
    result = [0] * 256
    for i in range(128):
        root = pow(17, -(2 * reverse(i) + 1), Q)
        for j in range(128):
            for k in (0, 1):
                result[2 * j + k] += f[2 * i + k] * pow(root, j, Q)
    return [number * pow(128, -1, Q) % Q for number in result]


def sample(seed, i, j):
    stream, numbers = hashlib.shake_128(seed + bytes([i, j])).digest(3000), []
    for a, b, c in zip(*[iter(stream)] * 3):
        numbers += [x for x in (a | (b & 15) << 8, b >> 4 | c << 4) if x < Q]
    return numbers[:256]


def noise(seed, number):
    b = bits(hashlib.shake_256(seed + bytes([number])).digest(128))
    return [(b[4 * i] + b[4 * i + 1] - b[4 * i + 2] - b[4 * i + 3]) % Q for i in range(256)]


def add(*polys):
    return [sum(numbers) % Q for numbers in zip(*polys)]


def compress(f, size):
    return pack([((x << size) * 2 + Q) // (2 * Q) % (1 << size) for x in f], size)


def encapsulate(public, chance):
    digest = hashlib.sha3_512(chance + hashlib.sha3_256(public).digest()).digest()
    key, seed = digest[:32], digest[32:]
    own = [undo_ntt(unpack(public[384 * i:384 * (i + 1)], 12)) for i in range(3)]
    secret = [noise(seed, i) for i in range(3)]
    message = b""
    for i in range(3):
        parts = [product(undo_ntt(sample(public[1152:], i, j)), secret[j]) for j in range(3)]
        message += compress(add(*parts, noise(seed, 3 + i)), 10)
    content = [bit * 1665 for bit in bits(chance)]
    parts = [product(own[j], secret[j]) for j in range(3)]
    return message + compress(add(*parts, noise(seed, 6), content), 4), key


def main():
    lines = []

    def line(kind, *data):
        lines.append(" ".join([kind, *(part.hex() or "-" for part in data)]))

    for size in [0, 1, 32, 100, 200, 1000]:
        secret, data = os.urandom(32), os.urandom(size)
        key = ed25519.Ed25519PrivateKey.from_private_bytes(secret)
        line("ed25519", secret, key.public_key().public_bytes(*RAW), data, key.sign(data))
    for i, size in enumerate([0, 1, 15, 16, 17, 63, 64, 65, 300, 1000]):
        # With all ones, everything is carried.
        make = (lambda n: b"\xFF" * n) if i in (4, 8) else os.urandom
        data, key = make(size), make(32)
        line("poly1305", key, data, poly1305.Poly1305.generate_tag(key, data))
        nonce, block = make(8), i
        cipher = Cipher(algorithms.ChaCha20(key, block.to_bytes(8, "little") + nonce), None).encryptor()
        line("chacha20", key, nonce, bytes([block]), data, cipher.update(data))
        first = make(16)
        cipher = Cipher(algorithms.AES(key[:16]), modes.CTR(first)).encryptor()
        line("counter", key[:16], first, data, cipher.update(data))
    for _ in range(4):
        key, chance = mlkem.MLKEM768PrivateKey.generate(), os.urandom(32)
        public = key.public_key().public_bytes(*RAW)
        assert ntt(undo_ntt(unpack(public[:384], 12))) == unpack(public[:384], 12)
        message, shared = encapsulate(public, chance)
        assert key.decapsulate(message) == shared
        line("ml-kem", public, chance, message, shared)
    (pathlib.Path(__file__).parent / "vectors.txt").write_text("\n".join(lines) + "\n")


main()
