"""Durable, byte-validated synthetic accounts for disposable guest fixtures."""
import re
import shlex

OWNERS = (("mount-owner", 1000, 1000), ("mount-owner-two", 1001, 1001))
READER = (("reader", 1000, 1000),)


def records(accounts):
    accounts = tuple(accounts)
    names = set()
    for name, uid, gid in accounts:
        if not isinstance(name, str) or not re.fullmatch(r"[a-z][a-z0-9-]{0,31}", name) or name in names:
            raise ValueError("invalid or duplicate fixture account name")
        if any(type(value) is not int or not 0 < value < 2**32 - 1 for value in (uid, gid)):
            raise ValueError("invalid fixture account identity")
        names.add(name)
    if not accounts:
        raise ValueError("fixture accounts are required")
    return [(name, f"{name}:x:{uid}:{gid}::/tmp:/bin/sh") for name, uid, gid in accounts]


def byte_validation():
    return ("test -f /etc/passwd && test ! -L /etc/passwd\n"
            "account_bytes=$(stat -c %s /etc/passwd)\n"
            "test \"$account_bytes\" -le 1048576\n"
            "account_clean=$(tr -d '\\000\\r' < /etc/passwd | wc -c)\n"
            "if [ \"$account_bytes\" -ne \"$account_clean\" ] || "
            "{ [ \"$account_bytes\" -ne 0 ] && "
            "[ \"$(tail -c 1 /etc/passwd | od -An -tu1 | tr -d '[:space:]')\" != 10 ]; }; then\n"
            "  printf 'FIXTURE_ACCOUNT_INVALID bytes=%s clean=%s\\n' \"$account_bytes\" \"$account_clean\"\n"
            "  exit 1\nfi\n")


def row_validation(rows, required):
    program = ""
    for index, (name, row) in enumerate(rows):
        program += f'$1 == "{name}" {{ count{index}++; if ($0 != "{row}") bad=1 }} '
    condition = " || ".join(f"count{index} {'!=' if required else '>'} 1" for index in range(len(rows)))
    program += (f'END {{ if (bad || {condition}) {{ '
                'printf "FIXTURE_ACCOUNT_INVALID canonical rows\\n"; exit 1 } }')
    return f"awk -F: {shlex.quote(program)} /etc/passwd\n"


def account_userdata(accounts):
    rows = records(accounts)
    script = "set -eu\nLC_ALL=C\nexport LC_ALL\n" + byte_validation() + row_validation(rows, False)
    for name, row in rows:
        script += (f"grep -q {shlex.quote('^' + name + ':')} /etc/passwd || "
                   f"printf '%s\\n' {shlex.quote(row)} >> /etc/passwd\n")
    return script + byte_validation() + row_validation(rows, True) + "sync /etc/passwd /etc\n"


def account_diagnostics(accounts):
    rows = records(accounts)
    program = ""
    for index, (name, row) in enumerate(rows):
        program += f'$1 == "{name}" {{ count{index}++; if ($0 == "{row}") exact{index}++ }} '
    program += "END { "
    for index, (name, _row) in enumerate(rows):
        program += (f'printf "synthetic account {name} count=%d canonical=%d\\n", count{index}, '
                    f'(bytes_valid && count{index} == 1 && exact{index} == 1); ')
    program += "}"
    return ("LC_ALL=C; export LC_ALL\n"
            "stat -c 'account inode=%i dev=%d bytes=%s' /etc/passwd\n"
            "printf 'account boot='; cat /proc/sys/kernel/random/boot_id\n"
            "account_bytes=$(stat -c %s /etc/passwd)\n"
            "if [ \"$account_bytes\" -le 1048576 ]; then\n"
            "  account_clean=$(tr -d '\\000\\r' < /etc/passwd | wc -c)\n"
            "  printf 'account NULs=%s CRs=%s\\n' \"$(tr -cd '\\000' < /etc/passwd | wc -c)\" "
            "\"$(tr -cd '\\r' < /etc/passwd | wc -c)\"\n"
            "  bytes_valid=0\n"
            "  if [ \"$account_bytes\" -eq \"$account_clean\" ] && "
            "[ \"$(tail -c 1 /etc/passwd | od -An -tu1 | tr -d '[:space:]')\" = 10 ]; then bytes_valid=1; fi\n"
            f"  awk -F: -v bytes_valid=\"$bytes_valid\" {shlex.quote(program)} /etc/passwd\n"
            "fi\n")
