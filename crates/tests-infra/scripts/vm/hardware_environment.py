"""Live hardware client variables in new guest sessions of a running VM."""
import contextlib
import os

from .cli_shell import Shell
from .harness import wait_for

PROBE = 'printf "<%s>\\n" "${USBMUXD_SOCKET_ADDRESS-unset}"'


def verify(guest, granted):
    """A grant or revoke after boot reaches new `vm shell` sessions through guest control."""
    port = guest.status()["endpoints"]["usbmuxd"]
    assert port, "usbmuxd endpoint was not reserved"
    expected = f"<tcp://gateway.firemage.internal:{port}>" if granted else "<unset>"
    seen = []

    # Running sessions keep their environment, so every attempt opens a fresh one.
    def session():
        shell = Shell(guest.harness, [guest.vm, "--", "/bin/sh", "-c", PROBE])
        try:
            code, output = shell.wait(timeout=20)
        except AssertionError as error:
            # wait() closes the PTY once the CLI exits; closing it again could hit a reused fd.
            if shell.process.poll() is None:
                shell.process.kill()
                shell.process.wait(timeout=10)
                for descriptor in (shell.master, shell.slave):
                    with contextlib.suppress(OSError):
                        os.close(descriptor)
            seen.append(str(error)[-400:])
            return None
        seen.append(output[-400:])
        return code == 0 and expected in output

    try:
        wait_for(f"hardware variable {expected} in a new session", session, 30)
    except AssertionError as error:
        error.add_note(f"recent sessions: {seen[-3:]}")
        raise
