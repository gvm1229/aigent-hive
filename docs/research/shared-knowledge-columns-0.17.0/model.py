"""One column per computer: topics, tidying, answers, undo, erase, keep-here, lost state, reinstall (empty or from a backup), another cloud. Throwaway.
Usage: model.py first last [defect]"""
import random, sys
DEFECT = sys.argv[3] if len(sys.argv) > 3 else ""

class Cloud:
    def __init__(s): s.v = 0; s.rows = {}; s.erased = {}; s.text = set()
    def next(s): s.v += 1; return s.v
    def put(s, k, r): s.rows[k] = r; s.text.add(k[2])

def view(c, name):
    rows = {}
    for (n, w, f), r in c.rows.items():
        if n == name: rows.setdefault(f, []).append(r)
    said = {f for f, rs in rows.items() if any(r['said'] for r in rs)}
    ends = {}
    for f in said:
        on = [r for r in rows[f] if r['on']]
        es = [r for r in rows[f] if r['off'] and (r['off'] == 'forgot' or r['off'] in said)]
        if es and not any(all(r['v'] > e['seen'] for e in es) for r in on): ends[f] = max(es, key=lambda r: r['v'])['off']
    for f in sorted(ends):
        path, g = [], f
        while g in ends and ends[g] != 'forgot' and g not in path: path.append(g); g = ends[g]
        if g in path: del ends[min(path[path.index(g):])]
    return {f: ends.get(f, 'on') for f in said}

class PC:
    ids = 0
    def __init__(s, truth): s.truth, s.name = truth, 'app'; s.fresh(); s.local = {}
    def fresh(s): PC.ids += 1; s.id = PC.ids; s.reset(); s.first = True
    def reset(s): s.mine, s.shown, s.seen, s.keep, s.lost = {}, {}, 0, getattr(s, 'keep', set()), True
    def cur(s): return sorted(f for f, st in s.local.items() if st == 'on')
    def put(s, f, **k):
        if f in s.keep: return
        r = s.mine.setdefault(f, {'said': False, 'on': False, 'off': None, 'before': False}); r.update(k, dirty=True, seen=s.seen)
    def say(s, f, keep=False):
        if keep: s.keep.add(f)
        s.local[f] = 'on'; s.put(f, said=True, on=True, off=None)
    def end(s, f, by):
        s.local[f] = by
        if by in s.keep and DEFECT != 'keep-ends-public': return    # the replacement stays here, so the ending does too
        s.put(f, on=False, off=by)
    def sync(s, c):
        if s.lost:                                   # no memory: my column in the cloud tells what I said
            own = {k[2]: r for k, r in c.rows.items() if k[0] == s.name and k[1] == s.id}
            others = {k[2] for k in c.rows if k[0] == s.name and k[1] != s.id}
            for f, st in s.local.items():
                if f in s.keep or f in own or f in s.mine or f in c.erased: continue
                if f in others and not s.first and DEFECT != 'lost-claims-all': continue
                s.mine[f] = {'said': True, 'on': st == 'on', 'off': None if st == 'on' else (None if st in s.keep else st), 'before': f in others, 'dirty': True, 'seen': 0}
            for f, r in own.items(): s.mine.setdefault(f, dict(r, dirty=False))
            s.lost = s.first = False
        for f in [f for f, r in s.mine.items() if r['seen'] < c.erased.get(f, 0)]: del s.mine[f]
        for f, r in s.mine.items():
            if r.get('dirty'): c.put((s.name, s.id, f), {k: r[k] for k in ('said', 'on', 'off', 'seen', 'before')} | {'v': c.next()}); r['dirty'] = False
        s.seen = c.v; v = view(c, s.name)
        mark = {f: s.local[f] for f in s.keep if f in s.local and f not in c.erased}
        over = {f: st for f, st in s.local.items() if st in s.keep and v.get(f) == 'on'}
        s.local = {**v, **over, **mark}
    def leave(s, c, new):
        s.sync(c)
        for k in [k for k in c.rows if k[0] == s.name and k[1] == s.id]:
            r = c.rows.pop(k)
            if r['said']: c.put((new, s.id, k[2]), dict(r, v=c.next()))
        s.mine = {f: r for f, r in s.mine.items() if r['said']}; s.name = new; s.local = {f: st for f, st in s.local.items() if f in s.mine or f in s.keep}; s.sync(c)

def replay(old, new):
    """First computer on another cloud copies every column in the old order, with versions translated."""
    at = [(0, 0)]
    items = sorted([(r['v'], 'row', k, r) for k, r in old.rows.items()] + [(v, 'gone', f, None) for f, v in old.erased.items()], key=lambda x: x[0])
    tr = lambda v: max(n for o, n in at if o <= v)
    for v, kind, k, r in items:
        n = new.next()
        if kind == 'row': new.put(k, dict(r, v=n, seen=r['seen'] if DEFECT == 'old-numbers' else tr(r['seen'])))
        else: new.erased[k] = n
        at.append((v, n))
    return tr

def run(seed):
    random.seed(seed); PC.ids = 0; c = Cloud(); pcs = [PC(t) for t in random.choice(['PP', 'PPP', 'PQ', 'PPQ', 'PQQ'])]
    n = 0; said = {'P': set(), 'Q': set()}; ended = {'P': set(), 'Q': set()}; gone = set(); kept = set(); blur = set()
    for step in range(60):
        p = random.choice(pcs); r = random.random(); cur = p.cur(); T = p.truth
        if r < .25:
            n += 1; k = random.random() < .15; f = T + str(n) if random.random() < .9 else 'same%d' % random.randrange(3)
            if k and f in said['P'] | said['Q']: k = False
            if f in kept: continue
            old = random.choice(cur) if cur and random.random() < .4 else None
            stale = p.seen < c.erased.get(f, 0)
            if k: kept.add(f)
            p.say(f, k)
            if not stale: said[T].add(f); gone.discard(f) if p.seen >= c.erased.get(f, 0) else None
            if old and old != f: p.end(old, f); ended[T].add(old)
        elif r < .31 and len(cur) > 1: a, b = random.sample(cur, 2); p.end(a, b); ended[T].add(a)
        elif r < .36 and cur: f = random.choice(cur); p.end(f, 'forgot'); ended[T].add(f)
        elif r < .40 and cur:
            f = random.choice(cur)
            if p.seen >= c.erased.get(f, 0): said[T].add(f)
            p.say(f)
        elif r < .43 and cur:
            f = random.choice(cur)
            if f in p.keep: continue
            p.sync(c); c.erased[f] = c.next(); gone.add(f); [x.discard(f) for x in said.values()]
            c.text.discard(f)
            for k in [k for k in c.rows if k[2] == f]: del c.rows[k]
            p.mine.pop(f, None); p.sync(c)
        elif r < .45: [p.local.pop(f) for f in list(p.local) if random.random() < .5 and f not in p.keep and not p.mine.get(f, {}).get('dirty')]
        elif r < .47: p.sync(c); p.reset()                                   # state lost, files and own number stay
        elif r < .485:                                                       # reinstall; what was sent is safe
            p.sync(c); back = dict(p.local); kp = p.keep; p.fresh(); p.keep = kp
            if random.random() < .5: p.local = back; blur |= set(back)
            else: p.local = {}; p.keep = set(); said[T] -= kp; p.first = False
        elif r < .49:
            old = c; [q.sync(old) for q in pcs]; c = Cloud(); tr = replay(old, c)
            for q in pcs:
                q.seen = tr(q.seen)
                for x in q.mine.values(): x['seen'] = tr(x['seen'])
        else: p.sync(c)
    for _ in range(3): [p.sync(c) for p in pcs]
    if len({p.truth for p in pcs}) > 1:
        orphans = {k[1] for k in c.rows} - {p.id for p in pcs}               # columns of computers that are no more
        for p in pcs:
            if p.truth == 'Q': p.leave(c, 'app-2')
        for _ in range(3): [p.sync(c) for p in pcs]
    else: orphans = set()
    bad = []
    if kept & c.text: bad.append('kept text was sent')
    for f in gone:
        if f not in kept and (any(f in p.local for p in pcs) or any(k[2] == f for k in c.rows)): bad.append('not erased')
    for T in {p.truth for p in pcs}:
        g = [p for p in pcs if p.truth == T]
        if any({f: s for f, s in p.local.items() if f not in kept and s not in kept} != {f: s for f, s in g[0].local.items() if f not in kept and s not in kept} for p in g) and not kept: bad.append('views differ')
        if not orphans and not blur:
            for p in g:
                for f in p.local:
                    if f not in said[T] and f not in kept: bad.append('stranger')
            for f in said[T] - ended[T] - gone - kept:
                if g[0].local.get(f) != 'on' and g[0].local.get(f) not in kept: bad.append('lost')
        elif len({p.truth for p in pcs}) == 1:
            for f in said[T] - ended[T] - gone - kept:
                if g[0].local.get(f) != 'on' and g[0].local.get(f) not in kept: bad.append('lost after reinstall')
    v = c.v; [p.sync(c) for p in pcs]
    if c.v != v: bad.append('does not settle')
    return bad
if __name__ == '__main__':
    a, b = int(sys.argv[1]), int(sys.argv[2]); hits = {}; k = 0
    for s in range(a, b):
        x = run(s)
        if x: k += 1; [hits.setdefault(y, s) for y in x]
    print(DEFECT or 'rules', b - a, 'violating', k, hits)
