"""Exercise offline route cutover through the shipped CLI process."""
import hashlib
import json
import socket
import sqlite3
import subprocess
import time
import urllib.request
import uuid


def verify(binary, directory, env, prompted):
    directory.mkdir()
    data = directory / "data"
    prompted(["user", "bootstrap", "migration-owner", "--data-dir", str(data)], env, 2)
    database = data / "firemage.db"
    policy_id = str(uuid.uuid4())
    legacy = {"http": {"rules": [
        {"host": "inherited.example", "scheme": "https"},
        {"host": "direct.example", "scheme": "https", "upstream": {"mode": "direct"}},
    ]}}
    # The legacy fixture predates the migration journal table and explicit routes.
    with sqlite3.connect(database) as db:
        owner = db.execute("SELECT id FROM users WHERE username = ?", ("migration-owner",)).fetchone()[0]
        db.execute("INSERT INTO egress_policies VALUES (?, ?, ?, ?, ?)",
                   (policy_id, owner, "legacy", 1, json.dumps(legacy)))
        db.execute("DROP TABLE outbound_migration")
        db.execute("DELETE FROM seaql_migrations WHERE version = ?", ("m041_outbound_migration",))
    config = directory / "config.toml"
    config.write_text(f'[server]\ndata_dir = {json.dumps(str(data))}\n'
                      '[server.egress_upstream]\nurl = "http://proxy.example:3128"\ndns = "server"\n')
    original_config = config.read_bytes()

    def command(*args, success=True):
        result = subprocess.run([binary, "--config", config, *args], env=env,
                                capture_output=True, text=True, timeout=30)
        assert (result.returncode == 0) == success, f"{args}: {result.stderr}"
        return result.stdout + result.stderr

    rejected = command("serve", success=False)
    assert "migrate-outbound" in rejected
    before = hashlib.sha256(database.read_bytes()).digest()
    report = command("migrate-outbound", "--dry-run")
    assert "1 stored definitions" in report and "proxy.example" not in report
    assert hashlib.sha256(database.read_bytes()).digest() == before
    assert config.read_bytes() == original_config
    assert not (data / "outbound-migration-v1.json").exists()
    assert not (data / "outbound-migration-backup").exists()
    command("migrate-outbound")
    backup = data / "outbound-migration-backup"
    assert (backup / "config.toml").read_bytes() == original_config
    with sqlite3.connect(backup / "firemage.db") as db:
        assert db.execute("SELECT name FROM sqlite_master WHERE name = ?", ("outbound_migration",)).fetchone() is None
        assert json.loads(db.execute("SELECT spec FROM egress_policies WHERE id = ?", (policy_id,)).fetchone()[0]) == legacy
    journal = data / "outbound-migration-v1.json"
    for path in [backup, backup / "firemage.db", backup / "config.toml", journal, config]:
        assert path.stat().st_mode & 0o077 == 0, f"migration artifact is not private: {path.name}"
    with sqlite3.connect(database) as db:
        rules = json.loads(db.execute("SELECT spec FROM egress_policies WHERE id = ?", (policy_id,)).fetchone()[0])["http"]["rules"]
        proxy = rules[0]["connection"]["route"]
        assert proxy["mode"] == "proxy"
        assert rules[1]["connection"]["route"]["mode"] == "direct"
        assert db.execute("SELECT owner_id FROM upstream_proxies WHERE id = ?", (proxy["proxy"],)).fetchone()[0] == owner
        snapshot = list(db.iterdump())
    stable_config, stable_journal = config.read_bytes(), journal.read_bytes()
    command("migrate-outbound")
    assert config.read_bytes() == stable_config and journal.read_bytes() == stable_journal
    with sqlite3.connect(database) as db:
        assert list(db.iterdump()) == snapshot, "second apply changed catalog identity"
    with socket.socket() as reservation:
        reservation.bind(("127.0.0.1", 0))
        port = reservation.getsockname()[1]
    with (directory / "server.log").open("wb") as log:
        server = subprocess.Popen([binary, "--config", config, "serve", "--listen", f"127.0.0.1:{port}"],
                                  env=env, stdout=log, stderr=log)
        try:
            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            for _ in range(100):
                try:
                    with opener.open(f"http://127.0.0.1:{port}/health", timeout=1) as response:
                        assert json.load(response)["status"] == "ok"
                    break
                except OSError:
                    assert server.poll() is None, (directory / "server.log").read_text()
                    time.sleep(0.05)
            else:
                raise AssertionError("migrated server did not become ready")
            locked = command("migrate-outbound", "--dry-run", success=False)
            assert "stop serve/direct" in locked
        finally:
            server.terminate()
            try:
                server.wait(timeout=10)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()
    print("CLI migration passed: startup guard, dry-run, pre-schema private backups, owned routes, repeat apply and exclusive lock")
