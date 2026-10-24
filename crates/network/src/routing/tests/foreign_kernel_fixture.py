#!/usr/bin/python3
"""Actual namespace commands with only dummy-link inspection adapted to TAP type."""
import json
from pathlib import Path
import subprocess
import sys

root = Path(__file__).parent
tool, args = Path(__file__).name, sys.argv[1:]
text = sys.stdin.read() if tool == 'nft' and args == ['-f', '-'] else None
with (root / 'commands.jsonl').open('a') as log:
    log.write(json.dumps([tool, args, text]) + '\n')
result = subprocess.run([tool, *args], input=text, text=True, capture_output=True)
output = result.stdout
if result.returncode == 0 and tool == 'ip' and 'link' in args and 'show' in args:
    links = json.loads(output)
    for link in links:
        if link['ifname'] == 'fm0123456789':
            assert link['linkinfo']['info_kind'] == 'dummy', link
            link['linkinfo'] = {'info_kind': 'tun', 'info_data': {'type': 'tap'}}
    output = json.dumps(links)
sys.stdout.write(output)
sys.stderr.write(result.stderr)
sys.exit(result.returncode)
