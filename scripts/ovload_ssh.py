"""Run a shell script on Ovload's Docker host using Windows Credential Manager."""

import argparse
import base64
import getpass
import http.client
import socket
import sys
from pathlib import Path
from urllib.parse import unquote, urlsplit
from urllib.request import getproxies

import paramiko
import pywintypes
import win32cred

HOST = "47.96.235.250"
PORT = 18422
USERNAME = "root"
TARGET = f"OvloadGateway/ssh/{USERNAME}@{HOST}:{PORT}"


def connect_socket(proxy, timeout):
    if proxy == "direct":
        return socket.create_connection((HOST, PORT), timeout)
    settings = getproxies()
    url = settings.get("https") or settings.get("http")
    if not url:
        raise OSError("Windows has no HTTP proxy configured.")
    endpoint = urlsplit(url if "://" in url else "http://" + url)
    if endpoint.scheme != "http" or not endpoint.hostname:
        raise OSError("The configured proxy is not an HTTP CONNECT proxy.")
    headers = {}
    if endpoint.username is not None:
        credentials = f"{unquote(endpoint.username)}:{unquote(endpoint.password or '')}"
        headers["Proxy-Authorization"] = "Basic " + base64.b64encode(credentials.encode()).decode()
    connection = http.client.HTTPConnection(endpoint.hostname, endpoint.port or 80, timeout=timeout)
    connection.set_tunnel(HOST, PORT, headers=headers)
    try:
        connection.connect()
        sock = connection.sock
        connection.sock = None
        return sock
    finally:
        connection.close()


def credential():
    try:
        entry = win32cred.CredRead(TARGET, win32cred.CRED_TYPE_GENERIC)
    except pywintypes.error as error:
        if error.winerror == 1168:
            return None
        raise
    blob = entry["CredentialBlob"]
    return blob.decode("utf-16-le") if isinstance(blob, bytes) else blob


def save_credential(password):
    win32cred.CredWrite({
        "Type": win32cred.CRED_TYPE_GENERIC,
        "TargetName": TARGET,
        "UserName": USERNAME,
        "CredentialBlob": password,
        "Persist": win32cred.CRED_PERSIST_LOCAL_MACHINE,
    }, 0)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    operation = parser.add_mutually_exclusive_group(required=True)
    operation.add_argument("--probe", action="store_true", help="verify SSH connectivity and host key without logging in")
    operation.add_argument("--save-password", action="store_true", help="verify the password and save it for this Windows account")
    operation.add_argument("--script", type=Path, help="run a local shell script on the Docker host")
    parser.add_argument("--proxy", choices=("direct", "system"), default="direct", help="connect directly or use the Windows HTTP proxy")
    parser.add_argument("--password-stdin", action="store_true", help="read the SSH password from a private input pipe")
    args = parser.parse_args()
    if args.save_password and not args.password_stdin and not sys.stdin.isatty():
        parser.error("run --save-password from a local terminal")
    if args.password_stdin and (args.probe or sys.stdin.isatty()):
        parser.error("--password-stdin requires --save-password or --script and a private input pipe")
    script = args.script.read_bytes().replace(b"\r\n", b"\n") if args.script else None
    if args.probe:
        password = None
    elif args.password_stdin:
        password = sys.stdin.readline().rstrip("\r\n")
        if not password:
            parser.error("no password received through stdin")
    elif args.save_password:
        password = getpass.getpass("SSH password: ")
    else:
        password = credential()
    if args.save_password and not password:
        parser.error("no password entered")

    with connect_socket(args.proxy, 8) as sock, paramiko.SSHClient() as ssh:
        ssh.load_system_host_keys(str(Path.home() / ".ssh" / "known_hosts"))
        ssh.set_missing_host_key_policy(paramiko.RejectPolicy())
        try:
            ssh.connect(HOST, PORT, USERNAME, password=password, sock=sock, timeout=8,
                        banner_timeout=8, auth_timeout=12,
                        allow_agent=not args.probe and password is None,
                        look_for_keys=not args.probe and password is None)
        except paramiko.SSHException as error:
            if args.probe and str(error) == "No authentication methods available":
                print(f"SSH via {args.proxy}: host key verified")
                return 0
            if password is None and not args.probe and isinstance(error, paramiko.AuthenticationException):
                print("SSH key authentication failed. Run --save-password once from a local terminal.", file=sys.stderr)
                return 1
            raise
        if args.save_password:
            save_credential(password)
            print("SSH authentication passed; password saved in Windows Credential Manager.")
            return 0
        del password
        transport = ssh.get_transport()
        transport.set_keepalive(20)
        with transport.open_session() as channel:
            channel.set_combine_stderr(True)
            channel.exec_command("bash -s")
            channel.sendall(script)
            channel.shutdown_write()
            for block in iter(lambda: channel.recv(32768), b""):
                sys.stdout.buffer.write(block)
                sys.stdout.buffer.flush()
            return channel.recv_exit_status()


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, paramiko.SSHException, pywintypes.error) as error:
        # A connection exception can include a proxy address or server-supplied text.
        print(f"SSH operation failed: {type(error).__name__}", file=sys.stderr)
        sys.exit(1)
