"""Raw guest-side credential broker admission and connection lifetime assertions."""
import pathlib
import socket
import stat
import struct
import sys
import uuid


def exact(stream, count):
    data = b""
    while len(data) < count:
        chunk = stream.recv(count - len(data))
        if not chunk:
            raise EOFError("credential broker closed")
        data += chunk
    return data


def agent(gateway, binding):
    stream = socket.create_connection((gateway, 39022), timeout=10)
    stream.sendall(uuid.UUID(binding).bytes + struct.pack(">IB", 1, 11))
    size, = struct.unpack(">I", exact(stream, 4))
    assert 0 < size < 262144, size
    return stream, exact(stream, size)


def main():
    action = sys.argv[1]
    if action == "foreign":
        try:
            stream, response = agent(sys.argv[2], sys.argv[3])
        except (EOFError, OSError):
            print("FOREIGN_BINDING_DENIED", flush=True)
            return
        with stream:
            assert response[0] != 12, "foreign VM binding exposed agent identities"
            print("FOREIGN_BINDING_DENIED", flush=True)
    elif action == "hold":
        stream, response = agent(sys.argv[2], sys.argv[3])
        with stream:
            assert response[0] == 12 and struct.unpack(">I", response[1:5])[0] == 1, response[:5]
            print("AGENT_CONNECTION_HELD", flush=True)
            stream.settimeout(30)
            try:
                assert stream.recv(1) == b"", "revoked agent sent more bytes"
            except ConnectionResetError:
                pass
            print("REVOKED_CONNECTION_CLOSED", flush=True)
    elif action == "direct":
        try:
            with socket.create_connection((sys.argv[2], int(sys.argv[3])), timeout=3) as stream:
                assert not stream.recv(32).startswith(b"SSH-"), "guest bypassed its authorized SSH tunnel"
        except OSError:
            pass
        print("DIRECT_SSH_DENIED", flush=True)
    elif action == "public":
        files = 0
        for path in pathlib.Path("/run/firemage/credentials").rglob("*"):
            metadata = path.lstat()
            if stat.S_ISREG(metadata.st_mode):
                assert metadata.st_size < 131072 and metadata.st_uid == 0, path
                assert b"PRIVATE KEY" not in path.read_bytes(), f"private material projected: {path}"
                files += 1
        assert files >= 5, files
        print("PUBLIC_FILES_ONLY", flush=True)
    else:
        raise AssertionError(action)


if __name__ == "__main__":
    main()
