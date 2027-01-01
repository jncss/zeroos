#!/usr/bin/env python3
"""Makes again the files of this directory, which the tests of the encrypted connections use:

    python3 tests/tls/make.py

They are here so that "make test" needs neither this, nor the "cryptography" package of Python, nor
OpenSSL: those are the other implementations that the library is compared with. The authority and the
keys are made up, and the keys are not kept.

- vectors.txt: what each part has to give.
- certificates.txt: what servers could give, right and wrong, and the authorities that are trusted.
- recording-*.txt: whole connections with OpenSSL servers: what they send, and what the library does.
"""

import base64
import contextlib
import datetime
import hashlib
import ipaddress
import os
import pathlib
import random
import socket
import ssl
import subprocess
import tempfile
import time

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization as s
from cryptography.hazmat.primitives.asymmetric import ec, padding, rsa, x25519
from cryptography.hazmat.primitives.asymmetric.utils import (
    decode_dss_signature, encode_dss_signature)
from cryptography.hazmat.primitives.ciphers.aead import AESGCM, ChaCha20Poly1305
from cryptography.x509.oid import ExtendedKeyUsageOID, NameOID

HERE = pathlib.Path(__file__).parent
HASHES = [hashes.SHA256(), hashes.SHA384(), hashes.SHA512()]
DER, RAW = s.Encoding.DER, s.Encoding.Raw


def p256():
    return ec.generate_private_key(ec.SECP256R1())


def p384():
    return ec.generate_private_key(ec.SECP384R1())


def rsa_key(bits=2048):
    return rsa.generate_private_key(65537, bits)


def spki(key):
    return key.public_key().public_bytes(DER, s.PublicFormat.SubjectPublicKeyInfo)


def vectors():
    """Lines with a kind and some data, in hexadecimal, or "-" if there is none."""
    lines = []

    def add(kind, *data):
        lines.append(" ".join([kind, *(part.hex() or "-" for part in data)]))

    for size in [0, 1, 55, 56, 63, 64, 111, 112, 127, 128, 129, 300]:
        data = os.urandom(size)
        for bits in ["256", "384", "512"]:
            add("sha" + bits, data, hashlib.new("sha" + bits, data).digest())

    for i, size in enumerate([0, 1, 15, 16, 17, 63, 64, 65, 200, 256, 64, 300]):
        for kind, cipher, key_size in [("chacha", ChaCha20Poly1305, 32), ("gcm", AESGCM, 16)]:
            # With all ones, everything is carried.
            make = (lambda n: b"\xFF" * n) if i in (4, 10) else os.urandom
            key, nonce, header, data = make(key_size), make(12), make(i * 3), make(size)
            add(kind, key, nonce, header, data, cipher(key).encrypt(nonce, data, header))

    for _ in range(10):
        mine, other = (x25519.X25519PrivateKey.generate() for _ in range(2))
        public = [key.public_key().public_bytes(RAW, s.PublicFormat.Raw) for key in (mine, other)]
        secret = mine.private_bytes(RAW, s.PrivateFormat.Raw, s.NoEncryption())
        add("x25519", secret, *public, mine.exchange(other.public_key()))
    # These always give zero.
    for low in [0, 1]:
        add("x25519", secret, public[0], low.to_bytes(32, "little"), b"")

    def signature(kind, number, key, data, sign, is_right=True):
        add(kind, bytes([number]), spki(key), data, sign, bytes([is_right]))

    def signatures(kind, number, key, data, sign):
        signature(kind, number, key, data, sign)
        broken = bytearray(sign)
        broken[random.randrange(len(sign))] ^= 1 << random.randrange(8)
        signature(kind, number, key, data, broken, False)
        signature(kind, number, key, data + b"x", sign, False)
        signature(kind, (number + 1) % 3, key, data, sign, False)

    for bits in [2048, 2049, 3072, 4096]:
        key = rsa_key(bits)
        for number in [0, 1, 2] if bits == 2048 else [0]:
            data, kind = os.urandom(50), HASHES[number]
            signatures("pkcs1", number, key, data, key.sign(data, padding.PKCS1v15(), kind))
            pss = padding.PSS(padding.MGF1(kind), kind.digest_size)
            signatures("pss", number, key, data, key.sign(data, pss, kind))
    key = rsa_key(1024)
    signature("pkcs1", 0, key, b"", key.sign(b"", padding.PKCS1v15(), HASHES[0]), False)

    orders = {
        "secp256r1": 0xFFFFFFFF00000000FFFFFFFFFFFFFFFFBCE6FAADA7179E84F3B9CAC2FC632551,
        "secp384r1": int("F" * 48 + "C7634D81F4372DDF581A0DB248B0A77AECEC196ACCC52973", 16),
    }
    for make in [p256, p384]:
        for i in range(5):
            key = make()
            order = orders[key.curve.name]
            if i < 2:
                # The start of the curve, and its opposite.
                key = ec.derive_private_key([1, order - 1][i], key.curve)
            number, data = i % 3, os.urandom(50)
            sign = key.sign(data, ec.ECDSA(HASHES[number]))
            signatures("ecdsa", number, key, data, sign)
            r, t = decode_dss_signature(sign)
            signature("ecdsa", number, key, data, encode_dss_signature(r, order - t))
            for wrong in [(0, t), (r, 0), (order, t), (r, order), (r + order, t), (r, t + order)]:
                signature("ecdsa", number, key, data, encode_dss_signature(*wrong), False)
    (HERE / "vectors.txt").write_text("\n".join(lines) + "\n")


START = datetime.datetime(2026, 6, 1)
DAY = datetime.timedelta(days=1)


def name(text):
    return x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, text)])


def certificate(subject, key, issuer, issuer_key, authority=False, names=("server.test", "*.wild.test"),
                addresses=(), start=START, end=START + 3650 * DAY, kind=HASHES[0], most=None,
                purposes=None, signs=True, limits=None, extra=None):
    builder = (x509.CertificateBuilder().subject_name(name(subject)).issuer_name(name(issuer))
               .public_key(key.public_key()).serial_number(x509.random_serial_number())
               .not_valid_before(start).not_valid_after(end))
    add = builder.add_extension
    if authority is not None:
        add = add(x509.BasicConstraints(authority, most), True).add_extension
    if authority:
        usage = x509.KeyUsage(False, False, False, False, False, signs, True, False, False)
        builder = add(usage, True)
    elif names or addresses:
        everything = [x509.DNSName(text) for text in names]
        everything += [x509.IPAddress(ipaddress.ip_address(text)) for text in addresses]
        builder = add(x509.SubjectAlternativeName(everything), False)
    elif authority is not None:
        builder = builder.add_extension(x509.BasicConstraints(authority, most), True)
    if purposes:
        builder = builder.add_extension(x509.ExtendedKeyUsage(purposes), False)
    if limits:
        builder = builder.add_extension(x509.NameConstraints(*limits), True)
    if extra:
        unknown = x509.UnrecognizedExtension(x509.ObjectIdentifier("1.2.3.4"), b"x")
        builder = builder.add_extension(unknown, extra == "critical")
    return builder.sign(issuer_key, kind)


def certificates():
    """Lines with what it is, whether it is right, the server, and the certificates in Base64. Before
    them, the authorities, as in programs/src/tls/authorities.txt. Returns two of them, with their
    keys, for the recordings."""
    def encode(data):
        return base64.b64encode(data).decode()

    root, root_rsa, stranger = p384(), rsa_key(), p256()
    lines = []
    for title, key in [("Root", root), ("Root RSA", root_rsa)]:
        lines += [f"# {title}", f"{encode(name(title).public_bytes())} {encode(spki(key))}"]
    lines.append("")
    key, middle = p256(), p256()
    authority = certificate("Middle", middle, "Root", root, authority=True, kind=HASHES[1])

    def add(title, is_right, *chain, server="server.test"):
        chain = [encode(one.public_bytes(DER)) for one in chain]
        lines.append(" ".join([title, "right" if is_right else "wrong", server, *chain]))

    def own(title, is_right, server="server.test", **options):
        add(title, is_right, certificate("s", key, "Middle", middle, **options), authority, server=server)

    def through(title, is_right, server="server.test", leaf={}, **options):
        other = p256()
        options = {"authority": True, **options}
        add(title, is_right, certificate("s", key, "Other", other, **leaf),
            certificate("Other", other, "Root", root, **options), server=server)

    chain = [certificate("s", key, "Middle", middle), authority]
    add("normal", True, *chain)
    large = rsa_key()
    chain_rsa = [certificate("s", large, "Root RSA", root_rsa)]
    add("rsa", True, *chain_rsa)
    other = p384()
    add("p384", True, certificate("s", other, "Root RSA", root_rsa, kind=HASHES[2]))
    decoy = certificate("Middle", p256(), "Root", root, authority=True)
    add("disorder", True, chain[0], decoy, chain_rsa[0], authority)
    for server, is_right in [("SERVER.test.", True), ("a.wild.test", True), ("wild.test", False),
                             ("a.b.wild.test", False), ("other.test", False), ("127.0.0.1", False),
                             ("xserver.test", False), ("server.test.com", False)]:
        add("name", is_right, *chain, server=server)
    own("address", True, server="127.0.0.1", names=[], addresses=["127.0.0.1"])
    own("address-as-name", False, server="127.0.0.1", names=["127.0.0.1"])
    own("wide-names", False, names=["*.server.test", "*.", "*", "*.test"])
    own("only-old-name", False, names=[])
    own("expired", False, start=START - 90 * DAY, end=START - DAY)
    own("future", False, start=datetime.datetime(2051, 1, 1), end=datetime.datetime(2052, 1, 1))
    own("for-clients", False, purposes=[ExtendedKeyUsageOID.CLIENT_AUTH])
    own("for-servers", True, purposes=[ExtendedKeyUsageOID.SERVER_AUTH])
    own("unknown-critical", False, extra="critical")
    own("unknown-note", True, extra="note")
    add("missing", False, chain[0])
    add("stranger-with-known-name", False, certificate("s", key, "Root", stranger))
    add("stranger", False, certificate("s", key, "Stranger", stranger))
    add("itself", False, certificate("s", key, "s", key))

    dns, network = x509.DNSName, lambda text: x509.IPAddress(ipaddress.ip_network(text))
    through("limits", True, limits=([dns("test")], [dns("other.test")]))
    through("limits-itself", True, limits=([dns("server.test")], None))
    through("limits-others", False, limits=([dns("example.com"), dns("rver.test")], None))
    through("limits-denied", False, limits=(None, [dns("test")]))
    through("limits-address", True, server="127.0.0.1", leaf={"addresses": ["127.0.0.1"]},
            limits=([network("127.0.0.0/8")], [network("10.0.0.0/8")]))
    through("limits-address-others", False, server="127.0.0.1", leaf={"addresses": ["127.0.0.1"]},
            limits=([network("192.168.0.0/16")], None))
    through("not-an-authority", False, authority=False, names=())
    through("does-not-say-authority", False, authority=None, names=())
    through("cannot-sign", False, signs=False)
    through("authority-expired", False, start=START - 90 * DAY, end=START - DAY)
    through("authority-for-clients", False, purposes=[ExtendedKeyUsageOID.CLIENT_AUTH])
    through("authority-unknown-critical", False, extra="critical")
    first, second = p256(), p256()
    leaf = certificate("s", key, "B", second)
    below = certificate("B", second, "A", first, authority=True)
    for most, is_right in [(0, False), (1, True), (None, True)]:
        add(f"long-{most}", is_right, leaf, below,
            certificate("A", first, "Root", root, authority=True, most=most))
    (HERE / "certificates.txt").write_text("\n".join(lines) + "\n")
    return {"chacha": (key, chain), "gcm": (large, chain_rsa)}


def recordings(servers):
    """Each server says something twice. The first one is that of Python, and says goodbye. The second
    one asks for a certificate, and for new keys in the middle, and cuts the connection."""
    for title, (key, chain) in servers.items():
        with tempfile.TemporaryDirectory() as directory:
            # It has the new authorities inside.
            test = f"{directory}/test"
            subprocess.run(["rustc", "--edition", "2024", "--test", "-O", "-o", test,
                            HERE / "../library.rs"], check=True)
            paths = [f"{directory}/chain.pem", f"{directory}/key.pem"]
            pathlib.Path(paths[0]).write_bytes(b"".join(
                one.public_bytes(s.Encoding.PEM) for one in chain))
            private = key.private_bytes(s.Encoding.PEM, s.PrivateFormat.PKCS8, s.NoEncryption())
            pathlib.Path(paths[1]).write_bytes(private)

            def start(port):
                return subprocess.Popen(
                    [test, "--ignored", "--exact", "tls_tests::tls_record"],
                    env={**os.environ, "PORT": str(port), "FILE": str(HERE / f"recording-{title}.txt")})

            if title == "chacha":
                context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
                context.load_cert_chain(*paths)
                listener = socket.create_server(("127.0.0.1", 0))
                client = start(listener.getsockname()[1])
                connection = context.wrap_socket(listener.accept()[0], server_side=True)
                assert connection.cipher()[0] == "TLS_CHACHA20_POLY1305_SHA256"
                assert connection.recv(99) == b"hello\n"
                connection.sendall(b"first\n")
                connection.sendall(b"second\n")
                with contextlib.suppress(ssl.SSLError):
                    # The client still sends something after this.
                    connection.unwrap()
                connection.close()
                listener.close()
            else:
                port = 23456
                server = subprocess.Popen(
                    ["openssl", "s_server", "-accept", f"127.0.0.1:{port}", "-cert", paths[0],
                     "-cert_chain", paths[0], "-key", paths[1], "-naccept", "1", "-verify", "1",
                     "-ciphersuites", "TLS_AES_128_GCM_SHA256"],
                    stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                time.sleep(0.5)
                client = start(port)
                for line in [b"first\n", b"K\n", b"second\n", b"Q\n"]:
                    time.sleep(0.5)
                    server.stdin.write(line)
                    server.stdin.flush()
                server.wait(10)
            assert client.wait(10) == 0


if __name__ == "__main__":
    vectors()
    recordings(certificates())
