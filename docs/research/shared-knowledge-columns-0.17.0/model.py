"""Rules of the shared project knowledge, and a judge that does not look at them.

One column per computer. Every statement gets a tag, an ending stores the tags it saw, every erasure
adds a mark of its own, and a statement stores the marks it knows. Throwaway model, no product code.

  model.py first last [defect]     random orders; a defect breaks one rule on purpose
  model.py defects                 every defect must be found by random or fixed orders

The judge (`promise`) reads only the history: which command ran where, and which earlier commands had
been delivered to that computer. Delivery is logged by the cloud, never read from rows."""
import random, sys

D = ''                                                     # the defect of this run
def text(f): return f.split('/', 1)[1]

# ------------------------------------------------------------------ rules under test

def alive(r, f, marks): return set(marks.get(text(f), ())) <= set(r['knows'])

def view(rows, marks):
    by = {}
    for f, r in rows:
        if alive(r, f, marks): by.setdefault(f, []).append(r)
    said = {f for f in by if any(r['tag'] for r in by[f])}
    ends = {}
    for f in said:
        es = [r for r in by[f] if r['off'] and (r['off'] == 'forgot' or r['off'] != f and (r['off'] in said or D == 'no-replacement-check'))]
        if D == 'replacing-ends-nothing': es = [r for r in es if r['off'] == 'forgot']
        covered = {t for e in es for t in e['ends']}
        if es and all(r['tag'] in covered for r in by[f] if r['tag']): ends[f] = max(es, key=lambda r: (r['off'] == 'forgot', r['off'], sorted(r['ends'])))['off']
    if D != 'ring':
        for f in sorted(ends):
            path, g = [], f
            while g in ends and ends[g] != 'forgot' and g not in path: path.append(g); g = ends[g]
            if g in path: del ends[min(path[path.index(g):])]
    out = {}
    for f in said:
        ls = [r['label'] for r in by[f] if r['label']]
        if D == 'labels-without-number': top = [max(ls, key=lambda l: l['value'])] if ls else []
        else: top = [l for l in ls if not any(l['id'] in o['saw'] for o in ls)]
        out[f] = (ends.get(f, 'on'), max((l['value'] for l in top), default=None))
    return out

class Cloud:
    """rows[(column, fact)], about[column] = (times changed, project name), marks[text] = set of marks."""
    def __init__(s): s.rows, s.marks, s.about, s.raw = {}, {}, {}, set()

def copy(r): return {a: (set(b) if isinstance(b, set) else b) for a, b in r.items()}
NEW = lambda: {'n': 0, 'tag': None, 'off': None, 'ends': set(), 'knows': set(), 'label': None, 'before': False, 'log': set()}   # `log` is for the judge only

class PC:
    def __init__(s, w, truth, cloud):
        s.w, s.truth, s.cloud, s.rows_, s.dirty, s.marks, s.about = w, truth, cloud, {}, set(), {}, {}
        s.keep, s.kept_ends, s.files, s.linked, s.pending, s.retired = set(), {}, {}, False, [], []
        w.count += 1; s.id = w.count; w.owner[s.id] = truth; w.past[s.id] = set(); s.about[s.id] = (1, 'app'); w.column[s.id] = 'app'
    @property
    def name(s): return s.about[s.id][1]
    def number(s): s.w.tags += 1; return (s.w.tags * 7919 % 100003, s.id)
    def rows(s): return [(f, r) for (c, f), r in s.rows_.items() if s.about.get(c, (0, None))[1] == s.name]
    def mine(s, f):
        r = s.rows_.setdefault((s.id, f), NEW()); s.dirty.add(f); r['n'] += 1; r['knows'] = set(s.marks.get(text(f), ())); r['log'] = set(s.w.by.get((s.id, f), ())); return r
    def refresh(s):
        """The screen: always computed again from all columns of this project, plus what stays here."""
        v = {f: st for f, (st, _) in view(s.rows(), s.marks).items()} if s.linked else dict(s.files)
        for f, by in s.kept_ends.items():
            if v.get(f) == 'on' and by in s.keep: v[f] = by
        if D != 'kept-vanishes':
            for f in s.keep: v[f] = 'on'
        s.files = v
    def current(s): return sorted(f for f, st in s.files.items() if st == 'on')
    def shared(s): return [f for f in s.current() if f not in s.keep]
    def tags(s, f): return {r['tag'] for g, r in s.rows() if g == f and r['tag'] and alive(r, g, s.marks)}
    # -- commands
    def say(s, f, value=None, before=False):
        s.w.note(s, 'say', f, value=value if s.linked else None, before=before)
        if not s.linked: s.files[f] = 'on'; return
        r = s.mine(f); r['tag'] = s.number(); r['before'] = before
        if D != 'restating-keeps-my-ending': r['off'], r['ends'] = None, set()
        if value is not None: s.relabel(f, value)
        s.refresh()
    def relabel(s, f, value, note=False):
        if not s.linked: return
        if note: s.w.note(s, 'label', f, value=value)
        saw = {x['label']['id'] for g, x in s.rows() if g == f and x['label']}
        r = s.mine(f); r['label'] = dict(id=s.number(), value=value, saw=saw | (r['label'] or {'saw': set()})['saw'])
    def end(s, f, by):
        if by in s.keep: s.kept_ends[f] = by; s.refresh(); return
        s.w.note(s, 'end', f, by=by)
        if not s.linked: s.files[f] = by; return
        seen = s.tags(f); r = s.mine(f); r['off'] = by; r['ends'] = r['ends'] | seen; s.refresh()
    def keep_new(s, f, old): s.keep.add(f); s.w.kept.add(f); s.files[f] = 'on'; old and s.end(old, f); s.refresh()
    def keep_shared(s, f):                                    # refused: other computers have it already
        if D == 'keep-after-sending' and s.linked: s.keep.add(f); s.w.secret.add(f); s.refresh()
    def release(s, f):
        s.keep.discard(f); s.w.kept.discard(f); s.say(f)
        for g in [g for g, by in s.kept_ends.items() if by == f]:
            del s.kept_ends[g]; s.refresh()
            if s.files.get(g) == 'on': s.end(g, f)
    def erase(s, f):                                          # needs the network, and leaves nothing pending
        if not s.linked or not s.sync() or f in s.keep or s.files.get(f) is None: return
        m = s.number(); s.w.note(s, 'erase', f); s.w.mark[m] = s.w.events[-1]['i']
        if D == 'erasure-sent-later': s.pending.append((text(f), m)); return
        s.post(text(f), m); s.sync()
    def post(s, t, m):
        if D == 'one-mark-per-text': s.cloud.marks[t] = {m}
        else: s.cloud.marks.setdefault(t, set()).add(m)
        s.cloud.raw = {f for f in s.cloud.raw if text(f) != t}
    # -- sync
    def sync(s, die=False):
        c = s.cloud
        if not s.linked: return False
        if s.pending and random.random() < .3: [s.post(t, m) for t, m in s.pending]; s.pending = []
        for t, m in c.marks.items():
            if D == 'one-mark-per-text': s.marks[t] = set(m)
            else: s.marks.setdefault(t, set()).update(m)
        for t, m in s.marks.items():                          # what this computer knows and this cloud does not
            if D != 'marks-stay-behind' and not (D == 'one-mark-per-text' and t in c.marks): c.marks.setdefault(t, set()).update(m); c.raw = {f for f in c.raw if text(f) != t}
        if D != 'dead-rows-stay':
            for k in [k for k, r in c.rows.items() if not alive(r, k[1], c.marks)]: del c.rows[k]
        for k in [k for k, r in s.rows_.items() if not alive(r, k[1], s.marks)]: del s.rows_[k]; k[0] == s.id and s.dirty.discard(k[1])
        # one rule for every column, mine or not: of two copies of a row, the one changed more often
        for k, a in c.about.items():
            if a[0] > s.about.get(k, (0,))[0]: s.about[k] = a
        for k, r in c.rows.items():
            if k not in s.rows_ or r['n'] > s.rows_[k]['n'] or (D == 'older-copy-wins' and k[0] != s.id): s.rows_[k] = copy(r)
        s.w.past[s.id] |= {i for f, r in s.rows() for i in r['log']} | {s.w.mark[m] for t in s.marks for m in s.marks[t]}; s.refresh()                                           # received; sending may still break off
        for k, a in sorted(s.about.items()):
            if a[0] > c.about.get(k, (0,))[0]: c.about[k] = a
        for k in sorted(s.rows_):
            r = s.rows_[k]
            if D == 'only-my-column-moves' and k[0] != s.id: continue
            if k in c.rows and not (r['n'] > c.rows[k]['n'] or D == 'older-copy-wins'): continue
            if D == 'tags-taken-when-sending' and k[0] == s.id and r['off']: r['ends'] = r['ends'] | {x['tag'] for q, x in c.rows.items() if q[1] == k[1] and x['tag']}
            c.rows[k] = copy(r); c.raw.add(k[1])
            if die and random.random() < .4: return False     # sent, but the answer never came
        s.dirty = set(); return True
    def link(s):
        """First connection: only what is current here goes up, and the word of the cloud wins."""
        here = dict(s.files); s.linked = True; s.files = {}; s.sync(); s.join(here)
    def join(s, files):                                       # also an import and old files
        known = view(s.rows(), s.marks)
        for f, st in sorted(files.items()):
            if f in s.keep: continue
            if st != 'on':
                if D == 'first-connection-sends-forgotten' and f in known: seen = s.tags(f); r = s.mine(f); r['off'], r['ends'] = 'forgot', seen
                continue
            if s.marks.get(text(f)) and D != 'old-files-beat-marks': continue
            if f in known and known[f][0] != 'on' and D != 'old-files-beat-endings': continue
            if (s.id, f) in s.rows_ and s.rows_[s.id, f]['tag']: continue
            s.say(f, before=True)
        s.refresh(); s.sync()
    def rename(s, new):                                       # one row changes: the heading of the column
        if not s.sync(): return False
        for i in [s.id] + s.retired: s.about[i] = (s.about.get(i, (0,))[0] + 1, new); s.w.column[i] = new
        s.refresh(); return True
    def lose_copy(s): s.rows_ = {k: r for k, r in s.rows_.items() if k[0] == s.id and k[1] in s.dirty}; s.marks = {} if not s.dirty else s.marks; s.about = {s.id: s.about[s.id]}
    def change_cloud(s, new): s.sync() if random.random() < .7 else None; s.cloud = new; s.sync()

# ------------------------------------------------------------------ history and judge

class World:
    def __init__(s): s.events, s.by, s.past, s.column, s.owner, s.count, s.tags, s.kept, s.secret, s.mark = [], {}, {}, {}, {}, 0, 0, set(), set(), {}
    # `shown`: a command speaks about the project on the screen, not about other projects
    def note(s, p, do, f, by=None, value=None, before=False):
        i = len(s.events); s.events.append(dict(i=i, who=p.id, do=do, f=f, by=by, value=value, before=before, past=set(s.past[p.id]), linked=p.linked,
            shown={j for j in s.past[p.id] if p.about.get(s.events[j]['who'], (0, None))[1] == p.name}))
        s.past[p.id].add(i); s.by.setdefault((p.id, f), set()).add(i)

def promise(w, name):
    """What everybody in `name` should see. Returns fact -> (current?, facts that replaced it, allowed values)."""
    ev = [e for e in w.events if w.column[e['who']] == name and e['linked']]
    gone = {}
    for e in w.events:
        if e['do'] == 'erase': gone.setdefault(text(e['f']), set()).add(e['i'])
    fine = lambda e: gone.get(text(e['f']), set()) <= e['past']
    def stale(e):                                              # a file without a command says nothing against what was known
        if not e['before']: return False
        if any(w.events[i]['do'] == 'erase' and text(w.events[i]['f']) == text(e['f']) for i in e['past']): return True
        here = [w.events[i] for i in e['shown'] if w.events[i]['f'] == e['f']]; s = [x['i'] for x in here if x['do'] == 'say' and x['linked'] and not stale(x)]
        return any(x['do'] == 'end' and x['linked'] and x['by'] == 'forgot' and set(s) <= x['shown'] for x in here)
    says, ends, labels = {}, {}, {}
    for e in ev:
        if not fine(e) or stale(e): continue
        if e['do'] == 'say':
            says.setdefault(e['f'], []).append(e); ends[e['f']] = [x for x in ends.get(e['f'], []) if x['who'] != e['who']]
        if e['do'] == 'end': ends.setdefault(e['f'], []).append(e)
        if e['value'] is not None: labels.setdefault(e['f'], []).append(e)
    out = {}
    for f, ss in says.items():
        es = {}
        for e in ends.get(f, []): es.setdefault(e['who'], []).append(e)
        good, saw = [], set()
        for x in es.values():                                  # the last ending of a computer names the reason
            if x[-1]['by'] == 'forgot' or x[-1]['by'] in says and x[-1]['by'] != f: good.append(x[-1]['by']); saw |= {i for e in x for i in e['shown']}
        newest = [s for s in ss if not any(o['who'] == s['who'] and o['i'] > s['i'] for o in ss)]
        on = not good or any(s['i'] not in saw for s in newest)
        ls = labels.get(f, []); ls = [l for l in ls if not any(l['i'] in o['shown'] for o in ls)]
        out[f] = (on, set(good), {l['value'] for l in ls})
    return out

def in_ring(f, p):
    """Whether replacements lead from f back to f through ended facts only."""
    seen, todo = set(), [g for g in p[f][1] if g != 'forgot']
    if 'forgot' in p[f][1]: return False
    while todo:
        g = todo.pop()
        if g == f: return True
        if g in seen or p[g][0] or 'forgot' in p[g][1]: continue
        seen.add(g); todo += [h for h in p[g][1] if h != 'forgot']
    return False

def judge(w, pcs, when):
    bad = set()
    for name in {p.name for p in pcs}:
        want = promise(w, name); group = [p for p in pcs if p.name == name]
        for p in group:
            seen = {f: st for f, st in p.files.items() if f not in p.keep}
            for f, st in seen.items():
                hidden = st in p.keep
                if f not in want: bad.add('shows what nobody here said'); continue
                if st == 'on' and not want[f][0] and not in_ring(f, want): bad.add('an ended fact is back')
                if want[f][0] and st != 'on' and not hidden: bad.add('a current fact is ended')
            for f in want:
                if f not in seen and f not in p.keep: bad.add('a fact disappeared')
            for f in seen:
                path, g = set(), f
                while seen.get(g) not in ('on', 'forgot', None) and g not in path: path.add(g); g = seen[g]
                if g in path or (seen.get(g) is None and g not in p.keep): bad.add('replaced by nothing')
            if any(p.files.get(f) != 'on' for f in p.keep): bad.add('a kept fact left the screen')
            vals = {f: v for f, (_, v) in view(p.rows(), p.marks).items()}
            for f, v in vals.items():
                if f in want and want[f][2] and v != max(want[f][2]): bad.add('a newer date or pin is ignored')
        shown = [{f: st for f, st in p.files.items() if f not in p.keep and st not in p.keep} for p in group]
        for a in shown:
            for b in shown:
                if any(a[f] != b[f] for f in a if f in b): bad.add('screens differ')
    clouds = {id(p.cloud): p.cloud for p in pcs}.values()
    for c in clouds:
        if (w.kept | w.secret) & (c.raw | {k[1] for k in c.rows}) or any(r['off'] in w.kept for r in c.rows.values()): bad.add('a kept fact was sent')
        for k, r in c.rows.items():
            for e in w.events:
                if e['do'] == 'erase' and text(e['f']) == text(k[1]) and not any(x['do'] in ('say', 'end', 'label') and x['f'] == k[1] and x['who'] == k[0] and e['i'] in x['past'] for x in w.events): bad.add('erased text is in the cloud')
    return {when + b for b in bad}

def settle(pcs):
    for _ in range(4): [p.sync() for p in pcs]

def run(seed):
    random.seed(seed); w = World(); cloud = Cloud(); pcs = [PC(w, t, cloud) for t in random.choice(['PP', 'PPP', 'PQ', 'PPQ', 'PQQ'])]; n = 0; bad = set(); newest = cloud
    for step in range(70):
        p = random.choice(pcs); r = random.random(); cur = p.shared(); v = random.choice([None, None, random.randrange(100)])
        if step in (6, 9, 14):
            q = pcs[(6, 9, 14).index(step)] if (6, 9, 14).index(step) < len(pcs) else None
            if q and not q.linked: q.link()
            continue
        if r < .22:
            n += 1; f = 't%d/%s%d' % (random.randrange(3), p.truth, n) if random.random() < .75 else 't%d/same%d' % (random.randrange(2), random.randrange(2))
            old = random.choice(cur) if cur and random.random() < .45 else None
            if random.random() < .15 and 'same' not in f: p.keep_new(f, old)
            elif f not in p.keep: p.say(f, v); old and old != f and p.end(old, f)
        elif r < .29 and len(cur) > 1: p.end(*random.sample(cur, 2))
        elif r < .34 and cur: p.end(random.choice(cur), 'forgot')
        elif r < .38 and cur: p.say(random.choice(cur), v)
        elif r < .42 and cur and p.linked: f = random.choice(cur); p.relabel(f, random.randrange(100), note=True); p.refresh()
        elif r < .45 and cur: p.erase(random.choice(cur))
        elif r < .47 and p.keep: p.release(random.choice(sorted(p.keep)))
        elif r < .48 and cur: p.keep_shared(random.choice(cur))
        elif r < .50: p.backup = dict(p.files)
        elif r < .52 and p.linked and getattr(p, 'backup', None): p.join({f: s for f, s in p.backup.items()})                    # an import of old knowledge
        elif r < .54 and p.linked: p.lose_copy(); p.sync()
        elif r < .555 and p.linked and not p.dirty and not p.pending:                                         # reinstalled
            keep = {f: s for f, s in getattr(p, 'backup', {}).items() if f not in p.keep} if random.random() < .5 else {}
            q = PC(w, p.truth, p.cloud); q.retired = p.retired + [p.id]; w.kept -= p.keep; q.files = keep; q.about[q.id] = (1, p.name); w.column[q.id] = p.name; pcs[pcs.index(p)] = q; q.link()
        elif r < .565 and newest is cloud and p.linked and p.cloud is cloud: newest = Cloud(); p.change_cloud(newest)
        elif r < .60 and p.linked and p.cloud is not newest: p.change_cloud(newest)
        elif r < .65: p.sync(die=True)
        elif r < .66: p.files = {f: s for f, s in p.files.items() if random.random() < .5 or f in p.keep}; p.sync()
        else: p.sync()
    for p in pcs:
        if not p.linked: p.link()
    for p in pcs:
        if p.cloud is not newest: p.change_cloud(newest)
    while any(p.pending for p in pcs): [p.sync() for p in pcs]
    settle(pcs); bad |= judge(w, pcs, '')
    movers = [p for p in pcs if p.truth == 'Q'] if len({p.truth for p in pcs}) > 1 else pcs
    for p in movers:
        p.rename('new')
        if p.shared() and random.random() < .5: p.end(random.choice(p.shared()), 'forgot')
        [q.sync() for q in pcs if random.random() < .5]
    settle(pcs); bad |= judge(w, pcs, 'after a rename: ')
    snap = lambda: sorted((k, sorted((a, str(sorted(b) if isinstance(b, set) else b)) for a, b in r.items())) for k, r in newest.rows.items())
    a = str(snap()); settle(pcs)
    if a != str(snap()): bad.add('never settles')
    return bad

DEFECTS = ['tags-taken-when-sending', 'old-files-beat-marks', 'old-files-beat-endings', 'marks-stay-behind', 'dead-rows-stay', 'first-connection-sends-forgotten',
           'older-copy-wins', 'only-my-column-moves', 'erasure-sent-later', 'one-mark-per-text', 'labels-without-number', 'keep-after-sending',
           'replacing-ends-nothing', 'kept-vanishes', 'ring', 'no-replacement-check', 'restating-keeps-my-ending']

def many(a, b):
    hits, k = {}, 0
    for s in range(a, b):
        x = run(s)
        if x: k += 1; [hits.setdefault(y, s) for y in x]
    return k, hits

if __name__ == '__main__':
    D = sys.argv[3] if len(sys.argv) > 3 else ''
    a, b = int(sys.argv[1]), int(sys.argv[2]); k, hits = many(a, b); print(D or 'rules', b - a, 'orders,', k, 'violating', hits)
