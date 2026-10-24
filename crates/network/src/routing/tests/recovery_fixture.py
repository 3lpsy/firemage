#!/usr/bin/python3
"""Stateful command boundary for routing recovery ordering tests."""
import ipaddress
import json
from pathlib import Path
import re
import sys

root = Path(__file__).parent
state = json.loads((root / 'state.json').read_text())
args = sys.argv[1:]
tool = Path(__file__).name
text = sys.stdin.read() if tool == 'nft' and args == ['-f', '-'] else None
with (root / 'commands.jsonl').open('a') as log:
    log.write(json.dumps([tool, args, text]) + '\n')

def references(route, device):
    return route.get('dev') == device or any(references(hop, device)
        for key in ('nexthops', 'multipath') for hop in route.get(key, []))

if tool == 'nft':
    if text is not None:
        for match in re.finditer(r'(?m)^(?:(add|delete) )?table (\w+) (\w+)(?:\s*\{\s*comment "([^"]*)";)?', text):
            action, family, name, comment = match.groups()
            existing = next((table for table in state['tables']
                             if (table['family'], table['name']) == (family, name)), None)
            if action == 'delete':
                state['tables'] = [table for table in state['tables'] if table is not existing]
            else:
                table = existing if existing is not None else {'family': family, 'name': name}
                if comment:
                    table['comment'] = comment
                if existing is None:
                    state['tables'].append(table)
    elif args == ['-j', 'list', 'ruleset']:
        print(json.dumps({'nftables': [{'table': table} for table in state['tables']]}))
    elif 'table' in args:
        name = args[-1]
        if name.endswith('pending'):
            table = next(table for table in state['tables'] if table['name'] == name)
            comment = f'comment "{table["comment"]}";' if 'comment' in table else ''
            print(f'table netdev {name} {{ {comment} chain ingress {{ type filter hook ingress device "{state["link"]["ifname"]}" priority -501; policy drop; }} }}')
        elif name == state['link']['ifname']:
            print(state['legacy_rules'])
        else:
            print('')
    else:
        raise AssertionError(args)
else:
    family = int(args[0] == '-6') if args[0] in ('-4', '-6') else None
    if 'show' in args:
        if 'link' in args:
            value = [state['link']] if state['link'] else []
        elif 'address' in args:
            value = state['addresses']
        elif 'route' in args:
            value = state['routes'][family]
        elif 'neigh' in args:
            device = args[args.index('dev') + 1]
            value = [row for row in state.get('neighbors', [])
                     if row['family'] == family and row['dev'] == device]
        else:
            value = state['rules'][family]
        print(json.dumps(value))
    elif 'get' in args:
        destination = args[args.index('get') + 1]
        print(json.dumps([route for route in state['routes'][family] if route['dst'].split('/')[0] == destination and route['table'] != 254]))
    elif args[:2] == ['link', 'set']:
        if 'alias' in args:
            if state.get('fail_alias_with_foreign'):
                state['routes'][0].append(state.pop('fail_alias_with_foreign'))
                (root / 'state.json').write_text(json.dumps(state))
                print('alias mutation failed', file=sys.stderr)
                sys.exit(1)
            state['link']['ifalias'] = args[-1]
        elif args[-1] in ('up', 'down'):
            state['link']['flags'] = ['UP'] if args[-1] == 'up' else []
            if args[-1] == 'down':
                for family in range(2):
                    state['routes'][family] = [route for route in state['routes'][family]
                                               if not references(route, state['link']['ifname'])]
        else:
            raise AssertionError(args)
    elif args[:2] == ['link', 'delete']:
        state['neighbors'] = [row for row in state.get('neighbors', [])
                              if row['dev'] != state['link']['ifname']]
        state['link'] = None
    elif args[1:3] == ['address', 'replace']:
        pass
    elif args[1:3] == ['neigh', 'replace']:
        assert len(args) == 10 and args[4] == 'lladdr' and args[6:9] == ['nud', 'permanent', 'dev'], args
        if state.get('fail_neighbor'):
            print('neighbor mutation failed', file=sys.stderr)
            sys.exit(1)
        device, destination = args[9], args[3]
        assert ipaddress.ip_address(destination).version == (6 if family else 4), args
        state['neighbors'] = [row for row in state.get('neighbors', [])
                              if (row['family'], row['dev'], row['dst']) != (family, device, destination)]
        state['neighbors'].append({'family': family, 'dev': device, 'dst': destination,
                                   'lladdr': args[5], 'state': ['PERMANENT']})
        if state.get('change_after_neighbor'):
            state['link'].update(state.pop('change_after_neighbor'))
    elif args[1:3] == ['rule', 'add']:
        state['rules'][family].append({'priority': int(args[args.index('priority') + 1]), 'src': 'all', 'table': int(args[args.index('lookup') + 1]), 'protocol': int(args[args.index('protocol') + 1])})
    elif args[1:3] == ['rule', 'del']:
        table = int(args[args.index('lookup') + 1])
        state['rules'][family] = [rule for rule in state['rules'][family] if rule['table'] != table]
    elif args[1] == 'route' and args[2] in ('add', 'replace', 'del'):
        unreachable = 'unreachable' in args
        destination = args[4 if unreachable else 3]
        table = int(args[args.index('table') + 1])
        state['routes'][family] = [route for route in state['routes'][family] if not (route['table'] == table and ipaddress.ip_network(route['dst'], strict=False) == ipaddress.ip_network(destination, strict=False))]
        if args[2] != 'del':
            route = {'dst': destination, 'table': table, 'protocol': int(args[args.index('proto') + 1]), 'metric': int(args[args.index('metric') + 1]), 'scope': args[args.index('scope') + 1], 'flags': []}
            if unreachable:
                route['type'] = 'unreachable'
            else:
                route.update(dev=args[args.index('dev') + 1], prefsrc=args[args.index('src') + 1])
            state['routes'][family].append(route)
    else:
        raise AssertionError(args)
(root / 'state.json').write_text(json.dumps(state))
