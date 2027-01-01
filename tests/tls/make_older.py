#!/usr/bin/env python3
"""Makes older.txt again: whole connections with OpenSSL servers of the previous version, TLS 1.2. See make.py.

    python3 tests/tls/make_older.py

First, the authority, as in programs/src/tls/authorities.txt. Then, for a server with an RSA key and for another
one with a P-256 key, what it sends and what the library does.
"""

import base64
import os
import pathlib
import subprocess
import tempfile
import time

from cryptography.hazmat.primitives import serialization as s

from make import HERE, certificate, name, p256, rsa_key, spki

PORT = 23457
root = p256()
authority = " ".join(base64.b64encode(part).decode() for part in [name("Root").public_bytes(), spki(root)])
parts = [authority]
(HERE / "older.txt").touch()
with tempfile.TemporaryDirectory() as directory:
    test, paths = f"{directory}/test", [f"{directory}/certificate.pem", f"{directory}/key.pem"]
    subprocess.run(["rustc", "--edition", "2024", "--test", "-O", "-o", test, HERE / "../library.rs"], check=True)
    for key in [rsa_key(), p256()]:
        own = certificate("s", key, "Root", root)
        pathlib.Path(paths[0]).write_bytes(own.public_bytes(s.Encoding.PEM))
        private = key.private_bytes(s.Encoding.PEM, s.PrivateFormat.PKCS8, s.NoEncryption())
        pathlib.Path(paths[1]).write_bytes(private)
        server = subprocess.Popen(
            ["openssl", "s_server", "-accept", f"127.0.0.1:{PORT}", "-cert", paths[0], "-key", paths[1],
             "-naccept", "1", "-tls1_2"],
            stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(0.5)
        file = pathlib.Path(directory) / "recording"
        client = subprocess.Popen(
            [test, "--ignored", "--exact", "tls_tests::tls_record_older"],
            env={**os.environ, "PORT": str(PORT), "FILE": str(file), "AUTHORITIES": authority})
        for line in [b"first\n", b"second\n", b"Q\n"]:
            time.sleep(0.5)
            server.stdin.write(line)
            server.stdin.flush()
        server.wait(10)
        assert client.wait(10) == 0
        parts.append(file.read_text().strip())
(HERE / "older.txt").write_text("\n\n".join(parts) + "\n")
