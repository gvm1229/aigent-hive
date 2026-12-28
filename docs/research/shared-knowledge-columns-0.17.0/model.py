"""Rule model: one column per computer, a tag on every statement, endings name the tags they end.
Throwaway. Usage: model.py first last [defect]
The check is independent of the rows: it replays every event with what its author knew then."""
import random, sys
DEFECT = sys.argv[3] if len(sys.argv) > 3 else ""

class Cloud:
    def __init__(s): s.rows, s.gone, s.texts = {}, {}, set()
    def put(s, k, r): s.rows[k] = dict(r); s.texts.add(k[2])

def text(f): return f.split('/')[1]          # a fact is topic/text; an erasure looks at the text only

def alive(r, f, gone): t = gone.get(text(f)); return t is None or r['knows'] == t

def view(rows, gone):
    """rows: list of (fact, row). Returns fact -> 'on' or how it ended."""
    by = {}
    for f, r in rows:
        if alive(r, f, gone): by.setdefault(f, []).append(r)
    said = {f for f, rs in by.items() if any(r['tag'] for r in rs)}
    ends = {}
    for f in said:
        es = [r for r in by[f] if r['off'] and (r['off'] == 'forgot' or (r['off'] in said and r['off'] != f))]
        if DEFECT == 'no-replacement-check': es = [r for r in by[f] if r['off']]
        covered = {t for e in es for t in e['ends']}
        open_ = [r for r in by[f] if r['tag'] and r['tag'] not in covered and not (r['before'] and es and DEFECT != 'before-wins')]
        if es and not open_: ends[f] = max(es, key=lambda r: (r['off'] == 'forgot', r['off'], sorted(r['ends'])))['off']
    if DEFECT != 'ring':
        for f in sorted(ends):
            path, g = [], f
            while g in ends and ends[g] != 'forgot' and g not in path: path.append(g); g = ends[g]
            if g in path: del ends[min(path[path.index(g):])]
    return {f: ends.get(f, 'on') for f in said}

class PC:
    n = 0
    def __init__(s, truth): PC.n += 1; s.id, s.truth, s.name, s.t = PC.n, truth, 'app', 0; s.mine, s.others, s.gone, s.keep, s.kept_ends = {}, {}, {}, set(), {}; s.local = {}; s.known = set(); s.fresh = False
    def rows(s): return [(f, r) for f, r in s.mine.items()] + [(k[1], r) for k, r in s.others.items()]
    def show(s):
        v = view(s.rows(), s.gone)
        for f, by in s.kept_ends.items():
            if v.get(f) == 'on' and by in s.keep: v[f] = by
        for f in s.keep: v[f] = 'on'
        s.local = v
    def cur(s): return sorted(f for f, st in s.local.items() if st == 'on')
    def row(s, f): return s.mine.setdefault(f, {'tag': None, 'off': None, 'ends': set(), 'before': False, 'knows': None})
    def say(s, f, before=False):
        s.t += 1; r = s.row(f); r.update(tag=(s.id, s.t), off=None, ends=set(), before=before, knows=s.gone.get(text(f)) if not before else None, dirty=True)
        s.show(); return r['tag']
    def end(s, f, by):
        if f in s.keep: s.keep.discard(f); s.show(); return
        if by in s.keep: s.kept_ends[f] = by; s.show(); return
        r = s.row(f); r.update(off=by, ends=r['ends'] | {x['tag'] for g, x in s.rows() if g == f and x['tag']}, knows=s.gone.get(text(f)), dirty=True); s.show()
    def push(s, c, die=False):
        for f in [f for f, r in s.mine.items() if not alive(r, f, c.gone)]: del s.mine[f]
        for f, r in list(s.mine.items()):
            if r.get('dirty'):
                c.put((s.name, s.id, f), {k: v for k, v in r.items() if k != 'dirty'})
                if die and random.random() < .5: return False      # sent, but not noted as sent
                r['dirty'] = False
        return True
    def sync(s, c, die=False):
        s.gone.update(c.gone)
        if DEFECT != 'leaves-dead-rows':
            for k in [k for k, r in c.rows.items() if not alive(r, k[2], c.gone)]: del c.rows[k]
        if not s.push(c, die): return False
        for k, r in c.rows.items():
            if k[0] == s.name and k[1] == s.id and k[2] not in s.mine: s.mine[k[2]] = dict(r)      # lost state: my column is the truth
        s.others = {(k[1], k[2]): dict(r) for k, r in c.rows.items() if k[0] == s.name and k[1] != s.id}; s.show(); return True
    def move(s, c, new, die=False):
        s.sync(c)
        for k in [k for k in c.rows if k[0] == s.name and k[1] == s.id]:
            if DEFECT == 'only-said' and not c.rows[k]['tag']: continue
            c.put((new, s.id, k[2]), c.rows[k])
        old = s.name; s.name = new
        for k in [k for k in c.rows if k[0] == old and k[1] == s.id]: del c.rows[k]
        s.sync(c)

def spec(events, name, gone, columns):
    """The promise, from the history: who said and ended what, knowing which statements."""
    ev = [e for e in events if columns[e['who']] == name]
    last = {}                                                     # a writer's newer word about a fact replaces its older one
    for e in ev: last.setdefault((e['who'], e['f']), []).append(e)
    live = {}
    for (w, f), es in last.items():
        say = [e for e in es if e['do'] == 'say']; end = [e for e in es if e['do'] == 'end' and (not say or e['i'] > say[-1]['i'])]
        live.setdefault(f, []).append((say[-1] if say else None, end))
    ok = lambda e, f: gone.get(text(f)) is None or e['knows'] == gone[text(f)]
    said = {f for f, x in live.items() if any(s and ok(s, f) for s, _ in x)}
    out = {}
    for f in said:
        ends = [e for _, es in live[f] for e in es if ok(e, f) and (e['by'] == 'forgot' or e['by'] in said and e['by'] != f)]
        says = [s for s, _ in live[f] if s and ok(s, f)]
        out[f] = not ends or any(not s['before'] and all(s['i'] not in e['past'] for e in ends) for s in says)
    return out

def run(seed):
    random.seed(seed); PC.n = 0; c = Cloud(); pcs = [PC(t) for t in random.choice(['PP', 'PPP', 'PQ', 'PPQ', 'PQQ'])]
    events, columns, n = [], {p.id: 'app' for p in pcs}, 0; past = {p.id: set() for p in pcs}; sent = {}; kept = set(); erased = set(); late = None
    def note(p, do, f, by=None, before=False):
        if f in kept: return
        e = dict(i=len(events), who=p.id, do=do, f=f, by=by, before=before, knows=p.gone.get(text(f)) if not before else None, past=set(past[p.id])); events.append(e); past[p.id].add(e['i'])
    def sync(p, die=False):
        ok = p.sync(c, die); p_events = {e['i'] for e in events if e['who'] == p.id and (lambda x, y: x is not None and (y is None or all(x[q] == y[q] for q in ('tag', 'off', 'ends'))))(c.rows.get((p.name, p.id, e['f'])), p.mine.get(e['f']))}
        sent[p.id] = p_events | sent.get(p.id, set())
        if ok: past[p.id] |= {i for w, s in sent.items() for i in s if columns[w] == p.name}
    for step in range(60):
        p = random.choice(pcs); r = random.random(); cur = [f for f in p.cur()]; pub = [f for f in cur if f not in p.keep]
        if r < .24:
            n += 1; f = ('t%d/%s%d' % (random.randrange(4), p.truth, n)) if random.random() < .8 else 't%d/same%d' % (random.randrange(2), random.randrange(2))
            if random.random() < .12 and 'same' not in f:
                p.keep.add(f); kept.add(f); old = random.choice(pub) if pub else None
                p.show(); p.end(old, f) if old else None
            else:
                p.say(f); note(p, 'say', f); old = random.choice(pub) if pub and random.random() < .4 else None
                if old and old != f: p.end(old, f); note(p, 'end', old, f)
        elif r < .31 and len(pub) > 1: a, b = random.sample(pub, 2); p.end(a, b); note(p, 'end', a, b)
        elif r < .36 and pub: f = random.choice(pub); p.end(f, 'forgot'); note(p, 'end', f, 'forgot')
        elif r < .40 and pub: f = random.choice(pub); p.say(f); note(p, 'say', f)
        elif r < .43 and pub:
            f = random.choice(pub); n += 1; c.gone[text(f)] = n; p.gone[text(f)] = n; c.texts = {x for x in c.texts if text(x) != text(f)}; p.show(); sync(p); erased.add(text(f))
        elif r < .45 and pub:                                          # files from an old backup come back as files, without a command
            f = random.choice(pub); p.backup = f
        elif r < .47 and getattr(p, 'backup', None):
            f = p.backup
            if f not in p.mine and not any(k[1] == f for k in p.others): p.say(f, before=True); note(p, 'say', f, before=True)
        elif r < .49: p.others = {}; p.gone = {}; [p.mine.pop(f) for f in list(p.mine) if not p.mine[f].get('dirty')]; sync(p)
        elif r < .50 and late is None: late = c; new = Cloud(); new.rows = {k: dict(v) for k, v in c.rows.items()}; new.gone = dict(c.gone) if DEFECT != 'no-marks-copied' else {}; new.texts = set(c.texts); c = new
        elif r < .55: sync(p, die=True)
        else: sync(p)
    for _ in range(3): [sync(p) for p in pcs]
    bad = []
    def check(when):
        for name in {p.name for p in pcs}:
            g = [p for p in pcs if p.name == name]; want = spec(events, name, c.gone, columns)
            for p in g:
                got = {f: st == 'on' for f, st in view(p.rows(), p.gone).items()}
                for f in set(want) | set(got):
                    a, b = want.get(f), got.get(f)
                    if a and not b: bad.append(when + ' lost')
                    if b and a is None: bad.append(when + ' stranger')
                    if b and a is False:                                # only a ring may keep one
                        rows = [r for h, r in p.rows() if h == f]
                        if not any(r['off'] not in (None, 'forgot') for r in rows): bad.append(when + ' came back')
                for f, st in view(p.rows(), p.gone).items():            # nobody ends for nothing
                    v = view(p.rows(), p.gone); seen = set(); x = f
                    while v.get(x) not in ('on', 'forgot', None) and x not in seen: seen.add(x); x = v[x]
                    if x in seen: bad.append(when + ' all ended')
                if any(text(f) == t and not alive(r, f, c.gone) for f, r in p.rows() for t in c.gone): bad.append(when + ' erased text stays')
            if any({f: s for f, s in view(p.rows(), p.gone).items()} != view(g[0].rows(), g[0].gone) for p in g): bad.append(when + ' views differ')
        if any(not alive(r, k[2], c.gone) for k, r in c.rows.items()): bad.append(when + ' erased row in cloud')
        if kept & c.texts or any(r['off'] in kept for r in c.rows.values()): bad.append('kept text sent')
    check('joined')
    movers = [p for p in pcs if p.truth == 'Q'] if len({p.truth for p in pcs}) > 1 else pcs   # undo, or all take a new name
    for p in movers: p.move(c, 'new'); columns[p.id] = 'new'; [sync(q) for q in pcs if random.random() < .5]
    for _ in range(3): [sync(p) for p in pcs]
    check('moved')
    if len({p.truth for p in pcs}) > 1:
        for p in pcs:
            for f in p.local:
                if 'same' not in f and f not in kept and text(f)[0] != p.truth and not any(e['f'] == f and e['do'] == 'say' and columns[e['who']] == p.name for e in events): bad.append('mixed')
    before = str(sorted((k, sorted((a, str(b)) for a, b in r.items())) for k, r in c.rows.items())); [sync(p) for p in pcs]
    if before != str(sorted((k, sorted((a, str(b)) for a, b in r.items())) for k, r in c.rows.items())): bad.append('does not settle')
    return bad
if __name__ == '__main__':
    a, b = int(sys.argv[1]), int(sys.argv[2]); hits = {}; k = 0
    for s in range(a, b):
        x = run(s)
        if x: k += 1; [hits.setdefault(y, s) for y in x]
    print(DEFECT or 'rules', b - a, 'violating', k, hits)
