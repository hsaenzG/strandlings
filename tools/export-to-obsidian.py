#!/usr/bin/env python3
"""Exports docs/ and the Kiro specs into an Obsidian vault folder as linked notes.

usage: export-to-obsidian.py <vault>/Projects/Strandlings
Notes are prefixed 'Strandlings - ' so wikilinks never collide with other projects' notes
(for example the 'Architecture' notes of other projects in the same vault).
"""
import os
import re
import shutil
import sys

repo = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
out = sys.argv[1]
P = 'Strandlings - '

NOTES = {  # relative doc path -> note title
    'README.md': 'Repository README',
    'docs/genesis-edition.md': 'Genesis Edition',
    'docs/architecture.md': 'Architecture',
    'docs/hardware.md': 'Hardware',
    'docs/awakening-sequence.md': 'Awakening Sequence',
    'docs/event-collectibles.md': 'Event Collectibles',
    'docs/event-achievements.md': 'Event Achievements',
    'docs/event-passport.md': 'Event Passport',
    'docs/social-sharing.md': 'Social Sharing',
    'docs/agent-tools.md': 'Agent Tools',
    'docs/game-mechanics.md': 'Game Mechanics',
    'docs/runner-mission.md': 'Runner Mission',
    'docs/japanese-review.md': 'Japanese Review',
    'docs/autonomy.md': 'Autonomy and Power',
    'docs/security.md': 'Security',
    'docs/cost-estimation.md': 'Cost Estimation',
    'docs/deployment.md': 'Deployment',
    'docs/local-development.md': 'Local Development',
    'docs/firmware-setup.md': 'Firmware and Protocol',
    'docs/demo-runbook.md': 'Demo Runbook',
    'docs/roadmap.md': 'Roadmap and Status',
    'docs/presentation/genesis-demo.md': 'Genesis Demo',
    'docs/presentation/influencer-experience.md': 'Influencer Experience',
    'docs/workshops/workshop-outline.md': 'Workshop Outline',
    'docs/README.md': 'Docs Index',
}
for f in sorted(os.listdir(os.path.join(repo, 'docs/adr'))):
    n = f[:-3]
    NOTES['docs/adr/' + f] = 'ADR ' + n[:4] + ' ' + n[5:].replace('-', ' ')
SPECS = sorted(os.listdir(os.path.join(repo, '.kiro/specs')))

by_base = {os.path.basename(k): P + v for k, v in NOTES.items() if k != 'README.md' and k != 'docs/README.md'}
by_base['README.md'] = P + 'Docs Index'


def fix(text):
    text = re.sub(r'!\[([^\]]*)\]\((?:\.\./)*assets/([^)]+)\)', r'![[\2]]', text)

    def link(m):
        label, target, anchor = m.group(1), m.group(2), m.group(3) or ''
        base = os.path.basename(target)
        if base in by_base:
            a = '#' + anchor[1:].replace('-', ' ').capitalize() if anchor else ''
            return f'[[{by_base[base]}{a}|{label}]]'
        return m.group(0)

    lines = []
    for ln in text.split('\n'):
        new = re.sub(r'\[([^\]]+)\]\(([^)#\s]+\.md)(#[^)]*)?\)', link, ln)
        if ln.lstrip().startswith('|'):
            new = re.sub(r'(\[\[[^\]|]+)\|', r'\1\\|', new)  # a bare pipe would split the table cell
        lines.append(new)
    text = '\n'.join(lines)
    text = re.sub(r'\[([^\]]+)\]\((?:\.\./)*adr/\)', f'[[{P}Decisions|\\1]]', text)
    return text


def front(title, tags, source):
    return f'---\ntitle: "{title}"\ntags: [{", ".join(tags)}]\nproject: Strandlings\nsource: {source}\nstatus: generated from the repository, edit the repo copy\n---\n\n'


os.makedirs(out, exist_ok=True)
os.makedirs(os.path.join(out, 'assets'), exist_ok=True)
for f in os.listdir(os.path.join(repo, 'docs/assets')):
    shutil.copy(os.path.join(repo, 'docs/assets', f), os.path.join(out, 'assets', f))

for rel, title in NOTES.items():
    src = open(os.path.join(repo, rel)).read()
    tags = ['strandlings', 'adr'] if rel.startswith('docs/adr') else ['strandlings', 'docs']
    name = P + title
    open(os.path.join(out, name + '.md'), 'w').write(front(name, tags, rel) + fix(src))

for s in SPECS:
    d = os.path.join(repo, '.kiro/specs', s)
    body = ''
    for part in ('requirements', 'design', 'tasks'):
        body += '\n' + open(os.path.join(d, part + '.md')).read().replace('# ', '## ', 1) + '\n'
    name = P + 'Spec ' + s.replace('-', ' ')
    open(os.path.join(out, name + '.md'), 'w').write(front(name, ['strandlings', 'kiro-spec'], '.kiro/specs/' + s) + fix(body))

# decisions index
adr = [v for k, v in NOTES.items() if k.startswith('docs/adr')]
open(os.path.join(out, P + 'Decisions.md'), 'w').write(
    front(P + 'Decisions', ['strandlings', 'adr'], 'docs/adr') + '# Decisions\n\n' + '\n'.join(f'- [[{P}{a}]]' for a in adr) + '\n')

# steering digest
steer = ''
for f in sorted(os.listdir(os.path.join(repo, '.kiro/steering'))):
    steer += f'\n## {f[:-3]}\n\n' + open(os.path.join(repo, '.kiro/steering', f)).read().split('\n', 1)[1] + '\n'
open(os.path.join(out, P + 'Kiro Steering.md'), 'w').write(front(P + 'Kiro Steering', ['strandlings', 'kiro-steering'], '.kiro/steering') + '# Kiro steering files\n' + steer)

print('exported', len(NOTES) + len(SPECS) + 2, 'notes to', out)
