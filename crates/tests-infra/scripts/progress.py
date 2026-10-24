"""Flushed host-side acceptance stages, with bounded progress during polling."""
from contextlib import contextmanager
from datetime import datetime, timezone
from functools import wraps
import time


def _label(value):
    return "".join(character if character.isprintable() else "?" for character in str(value))[:240]


def _emit(event, label, started, detail=""):
    stamp = datetime.now(timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")
    elapsed = time.monotonic() - started
    try:
        print(f"{stamp} {event} {label} elapsed={elapsed:.3f}s{detail}", flush=True)
    except OSError:
        pass  # A closed console must not replace the stage's result or original failure.


@contextmanager
def stage(label, *, timeout=None):
    label = _label(label)
    started = time.monotonic()
    next_update = started + 15
    _emit("START", label, started, "" if timeout is None else f" timeout={timeout}s")

    def heartbeat():
        nonlocal next_update
        now = time.monotonic()
        if now >= next_update:
            _emit("WAIT", label, started)
            next_update = now + 15

    try:
        yield heartbeat
    except BaseException as error:
        _emit("FAIL", label, started, f" error={type(error).__name__}")
        raise
    else:
        _emit("END", label, started)


def case(label):
    def decorate(function):
        @wraps(function)
        def wrapped(*args, **kwargs):
            return run(label, function, *args, **kwargs)
        return wrapped
    return decorate


def run(label, function, *args, **kwargs):
    with stage(label):
        return function(*args, **kwargs)
