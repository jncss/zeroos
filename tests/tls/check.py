#!/usr/bin/env python3
"""Tries the servers of encrypted connections with other programs: OpenSSL, curl and, if it is there, GnuTLS.
"make test" does not need it.

    make build/test-library && python3 tests/tls/check.py
"""

import os
import pathlib
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile
import time

TEST = pathlib.Path(__file__).parents[2] / "build/test-library"
failed = []


def check(title, is_right, detail=""):
    print("ok  " if is_right else "FAIL", title, "" if is_right else detail)
    if not is_right:
        failed.append(title)


def run(*command):
    result = subprocess.run(command, capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=30)
    return result.returncode, result.stdout + result.stderr


with tempfile.TemporaryDirectory() as directory:
    server = subprocess.Popen(
        [TEST, "--ignored", "--exact", "tls_server_tests::encrypted_server"],
        env={**os.environ, "DIRECTORY": directory}, stdout=subprocess.DEVNULL)
    try:
        file = pathlib.Path(directory)
        while not (file / "port").exists() or not (file / "port").read_text():
            time.sleep(0.1)
        port = int((file / "port").read_text())
        for name in ["authority", "good", "bad"]:
            run("openssl", "x509", "-inform", "DER", "-in", file / f"{name}.der", "-out", file / f"{name}.pem")
        authority = str(file / "authority.pem")
        print(run("openssl", "x509", "-in", authority, "-noout", "-text")[1])

        strict = ["openssl", "verify", "-x509_strict", "-CAfile", authority,
                  "-purpose", "sslserver"]
        for name, code in [("home.local", 0), ("x.home.arpa", 0), ("other.local", 2)]:
            result = run(*strict, "-verify_hostname", name, file / "good.pem")
            check(f"OpenSSL, certificate for {name}", (result[0] != 0) == (code != 0), result[1])
        result = run(*strict, file / "bad.pem")
        check("OpenSSL, not for a bank", "permitted subtree violation" in result[1], result[1])
        result = run("openssl", "req", "-inform", "DER", "-in", file / "request.der", "-verify", "-noout", "-text")
        check("OpenSSL, request", "verify OK" in result[1] and "DNS:a.example, DNS:*.b.example" in result[1],
              result[1])

        for cipher in ["TLS_CHACHA20_POLY1305_SHA256", "TLS_AES_128_GCM_SHA256"]:
            result = run("openssl", "s_client", "-connect", f"127.0.0.1:{port}", "-servername", "home.local",
                         "-CAfile", authority, "-verify_hostname", "home.local",
                         "-verify_return_error", "-ciphersuites", cipher)
            check(f"OpenSSL, {cipher}", "Verify return code: 0" in result[1] and cipher in result[1], result[1])
        result = run("openssl", "s_client", "-connect", f"127.0.0.1:{port}", "-tls1_2")
        check("OpenSSL, previous version", "protocol version" in result[1], result[1])

        context = ssl.create_default_context(cafile=authority)
        for name in ["home.local", "x.home.arpa", "bank.com", "local.com"]:
            is_right = name in ["home.local", "x.home.arpa"]
            try:
                with context.wrap_socket(socket.create_connection(("127.0.0.1", port)),
                                         server_hostname=name) as connection:
                    connection.sendall(b"GET / HTTP/1.1\r\n\r\n")
                    data = b""
                    while part := connection.recv(9999):
                        data += part
                check(f"Python, {name}", is_right and name.encode() in data and len(data) > 100_000)
            except ssl.SSLError as error:
                check(f"Python, {name}", not is_right, str(error))
        result = run("curl", "-sS", "--cacert", authority, "--connect-to", f"::127.0.0.1:{port}",
                     "https://home.local/")
        check("curl", result[0] == 0 and len(result[1]) > 100_000, result[1][:300])
        if shutil.which("gnutls-cli"):
            result = run("gnutls-cli", "--x509cafile", authority, "-p", str(port), "127.0.0.1",
                         "--sni-hostname", "home.local", "--verify-hostname", "home.local")
            check("GnuTLS", "Handshake was completed" in result[1], result[1])
    finally:
        server.kill()
        server.wait()
sys.exit(bool(failed))
