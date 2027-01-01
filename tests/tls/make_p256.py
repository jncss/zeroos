#!/usr/bin/env python3
"""Makes p256.txt again, which is what the keys of the curve P-256 are compared with: see make.py.

    python3 tests/tls/make_p256.py

Each line has a private key, its public key, some data, its signature as two numbers, another public key, and
the key that both agree on. In hexadecimal.
"""

import os
import pathlib

from cryptography.hazmat.primitives import hashes, serialization as s
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature

ORDER = 0xFFFFFFFF00000000FFFFFFFFFFFFFFFFBCE6FAADA7179E84F3B9CAC2FC632551
CURVE = ec.SECP256R1()


def public(key):
    return key.public_key().public_bytes(s.Encoding.X962, s.PublicFormat.UncompressedPoint)


lines = []
for number in [1, 2, 3, 15, 16, 17, ORDER - 1, ORDER - 2, ORDER // 2, 2**255, 2**128, *[None] * 40]:
    key = ec.derive_private_key(number, CURVE) if number else ec.generate_private_key(CURVE)
    other, data = ec.generate_private_key(CURVE), os.urandom(50)
    if number == 3:
        other = ec.derive_private_key(ORDER - 1, CURVE)
    sign = key.sign(data, ec.ECDSA(hashes.SHA256(), deterministic_signing=True))
    parts = [key.private_numbers().private_value.to_bytes(32), public(key), data,
             b"".join(part.to_bytes(32) for part in decode_dss_signature(sign)),
             public(other), key.exchange(ec.ECDH(), other.public_key())]
    lines.append(" ".join(part.hex() for part in parts))
(pathlib.Path(__file__).parent / "p256.txt").write_text("\n".join(lines) + "\n")
