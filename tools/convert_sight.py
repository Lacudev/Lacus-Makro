"""Turns MMacro's labels_data.py and buttons_data.py into assets/sight.json (run once; usage: convert_sight.py <MMacro folder>)."""
import json
import os
import sys

sys.path.insert(0, sys.argv[1])
sys.dont_write_bytecode = True
import buttons_data
import labels_data

out = {'ref': labels_data.REF, 'labels': {}, 'buttons': {}}
for name, chunks in labels_data.LABELS.items():
    out['labels'][name] = {'png': ''.join(chunks), 'adv': labels_data.ADV[name], 'chars': list(labels_data.CHARS[name])}
for name, pics in buttons_data.BUTTONS.items():
    out['buttons'][name] = [[l, t, w, h, ''.join(chunks)] for l, t, w, h, chunks in pics]
path = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'assets', 'sight.json')
with open(path, 'w', encoding='utf-8') as f:
    json.dump(out, f)
print(len(out['labels']), 'labels', len(out['buttons']), 'buttons', os.path.getsize(path), 'bytes')
