"""Rules of the shared project knowledge, and a judge that does not look at them.

One column per computer and folder, and one column that never leaves the computer. Every statement
gets a tag, an ending stores the tags it saw, every erasure adds a mark, a row stores the marks it
knows. Throwaway model, no product code.

  model.py first last [defect]     random orders; a defect breaks one rule on purpose
  model.py defects [orders]        every defect must be found by random orders or by fixed.py

The judge (`promise`) reads only the history: which command ran where, and which earlier commands
had been delivered to that computer. It checks every screen after every command, not only the end."""
import random, subprocess, sys

D = ''                                                     # the defect of this run
FAR = 10 ** 6                                              # no date is later than every date
def text(f): return f.split('/', 1)[1]
class Refused(Exception): pass

# ------------------------------------------------------------------ rules under test

def alive(r, f, marks): return set(marks.get(text(f), ())) <= set(r['knows'])
def plain(r):
    show = lambda y: sorted(y, key=str) if isinstance(y, set) else [(a, show(b)) for a, b in sorted(y.items(), key=str)] if isinstance(y, dict) else y
    return repr(show({a: b for a, b in r.items() if a != 'log'}))
def newer(a, b):                                           # rule 2: changed more often, then the content decides
    k = lambda r: (r['n'], '' if D == 'ties-stay' else plain(r))
    return k(a) > k(b)

def view(rows, marks):
    by = {}
    for f, r in rows:
        if alive(r, f, marks): by.setdefault(f, []).append(r)
    said = {f for f in by if any(r['tag'] for r in by[f])}
    ends = {}
    for f in said:
        es = [(g, tags) for r in by[f] for g, tags in r['ended'].items() if g == 'forgot' or g != f and (g in said or D == 'no-replacement-check')]
        if D == 'replacing-ends-nothing': es = [e for e in es if e[0] == 'forgot']
        covered = set().union(*(tags for _, tags in es), *(r['former'] for r in by[f] if D != 'my-older-tag-stays'))
        if es and all(r['tag'] in covered or '*' in covered or r['before'] and D != 'old-files-beat-endings' for r in by[f] if r['tag']): ends[f] = {g for g, _ in es}
    # follow every reason: an ended fact must lead to a current or a forgotten one, else its ring keeps its smallest fact
    why = {}
    while True:
        found = {f: min(g for g in ends[f] if g == 'forgot' or g in why or g not in ends) for f in ends if f not in why and any(g == 'forgot' or g in why or g not in ends for g in ends[f])}
        why.update(found)
        if found: continue
        lost = {f for f in ends if f not in why}
        if not lost or D == 'ring': why.update({f: min(ends[f]) for f in lost}); break
        def leads(f):
            seen, todo = set(), list(ends[f])
            while todo:
                g = todo.pop()
                if g not in seen and g in lost: seen.add(g); todo += ends[g]
            return seen
        del ends[min(f for f in lost if f in leads(f))]
    ends = why
    out = {}
    for f in said:
        got = {}
        for key in ('date', 'pin'):
            ls = [r['labels'][key] for r in by[f] if key in r['labels']]
            top = ls if D == 'labels-without-number' else [l for l in ls if not any(l['id'] in o['saw'] for o in ls)]
            if top: got[key] = max(l['value'] for l in top) if key == 'date' else max(top, key=lambda l: l['id'])['value']
        out[f] = (ends.get(f, 'on'), got)
    return out

class Cloud:
    def __init__(s): s.rows, s.marks, s.about, s.raw, s.log = {}, {}, {}, set(), set()

def copy(r): return {a: (copy(b) if isinstance(b, dict) else set(b) if isinstance(b, set) else b) for a, b in r.items()}
NEW = lambda: {'n': 0, 'tag': None, 'former': set(), 'ended': {}, 'knows': set(), 'labels': {}, 'before': False, 'log': set()}   # `log` is for the judge only

class PC:
    def __init__(s, w, truth, cloud, name='app'):
        s.w, s.truth, s.cloud = w, truth, cloud
        s.rows_, s.dirty, s.marks, s.about, s.files, s.linked, s.lost, s.retired, s.pending, s.own, s.unknown = {}, set(), {}, {}, {}, False, False, [], [], set(), None
        w.people += 1; s.me = w.people; w.past[s.me] = set(); s.new_column(name)
    def new_column(s, name):
        s.w.columns += 1; s.id = s.w.columns; s.w.holder[s.id] = s.me; s.about[s.id] = {'n': 1, 'name': name}; s.name_ = name; s.about[s.id]['log'] = s.w.note(s, 'name', name, column=s.id)
    @property
    def name(s): return s.about[s.id]['name'] if s.id in s.about else s.name_
    @property
    def here(s): return -s.me                               # the column that never leaves this computer
    def number(s): s.w.tags += 1; return (s.w.tags * 7919 % 100003, s.id)
    def rows(s): return [(f, r) for (c, f), r in s.rows_.items() if c == s.here or s.about.get(c, {}).get('name') == s.name]
    def private(s, f): return (s.here, f) in s.rows_ and bool(s.rows_[s.here, f]['tag'])
    def public(s, f): return any(k[1] == f and k[0] != s.here for k in s.rows_)
    def row(s, f, private=False):
        """The row a command changes. Without a copy of the columns nothing is known, so nothing is written."""
        r = s.rows_.setdefault((s.here if private else s.id, f), NEW()); private or s.dirty.add((s.id, f)); r['n'] += 1; r['knows'] = set(s.marks.get(text(f), ())); return r
    def ready(s):
        if s.linked and s.lost and D != 'writes-without-a-copy' and not s.sync(): raise Refused
    def refresh(s):
        """The screen: always computed again from all columns of this project."""
        if s.linked: s.files = {f: st for f, (st, _) in view(s.rows(), s.marks).items()}
    def current(s): return sorted(f for f, st in s.files.items() if st == 'on')
    def tags(s, f): return {r['tag'] for g, r in s.rows() if g == f and r['tag'] and alive(r, g, s.marks)}
    # -- commands
    def say(s, f, labels=None, before=False, private=False, anyway=False):
        s.ready()
        if private and s.linked and not anyway and (s.public(f) and D != 'private-after-sending'): raise Refused     # other computers may have it already
        private = private or s.private(f)
        i = s.w.note(s, 'say', f, before=before, private=private)
        if not s.linked:
            s.files[f] = 'on'
            if private: s.own.add(f)
            return
        r = s.row(f, private); r['former'] |= {r['tag']} - {None}; r['tag'] = s.number(); r['before'] = before and D != 'before-not-noted'; r['log'].add(i)
        for key, value in (labels or {}).items(): s.label(f, key, value)
        s.refresh()
    def label(s, f, key, value):
        s.ready()
        if not s.linked or f not in s.files: return
        i = s.w.note(s, 'label', f, key=key, value=value, private=s.private(f))
        saw = {x['labels'][key]['id'] for g, x in s.rows() if g == f and key in x['labels']}
        r = s.row(f, s.private(f)); r['log'].add(i); r['labels'][key] = dict(id=s.number(), value=value, saw=saw | r['labels'].get(key, {'saw': set()})['saw']); s.refresh()
    def end(s, f, by):
        s.ready()
        if s.linked and not {f, by} <= {'forgot', *s.files}: return          # it left the screen while the columns were read
        private = s.private(f) or by != 'forgot' and s.private(by)
        i = s.w.note(s, 'end', f, by=by, private=private)
        if not s.linked: s.files[f] = by; return
        if D == 'private-ending-is-sent': private = s.private(f)
        seen = s.tags(f); r = s.row(f, private); r['ended'][by] = r['ended'].get(by, set()) | (seen if D != 'private-ending-covers-all' or not private else seen | {'*'}); r['log'].add(i)
        if D != 'screen-waits-for-sync': s.refresh()
    def release(s, f):
        """Allow sending: what was private becomes an ordinary row, with its tag, its marks and what it ended."""
        s.ready()
        if not s.linked or not s.private(f): return
        i = s.w.note(s, 'release', f)
        for g in sorted({k[1] for k in s.rows_ if k[0] == s.here}):
            r = s.rows_[s.here, g]
            if g != f and r['tag'] and D != 'release-takes-others-along': continue                   # private itself
            go = {by: tags for by, tags in r['ended'].items() if by == f or g == f and (by == 'forgot' or s.public(by))}      # a private reason stays here, and so does its number
            if g != f and not go: continue
            o = s.rows_.setdefault((s.id, g), NEW()); o['n'] += 1; o['log'] |= r['log'] | {i}; o['knows'] |= r['knows']; s.dirty.add((s.id, g))
            for by, tags in go.items(): o['ended'][by] = o['ended'].get(by, set()) | tags; del r['ended'][by]
            if r['tag'] and (g == f or D == 'release-takes-others-along'): o['former'] |= r['former'] | {o['tag']} - {None}; o['tag'], o['before'] = r['tag'], r['before']; o['labels'].update(r['labels']); r['tag'], r['before'], r['labels'] = None, False, {}
            if not r['ended'] and not r['tag'] and not r['labels']: del s.rows_[s.here, g]
        s.refresh()
    def erase(s, f):
        """Needs the network, and leaves nothing pending. A text no other computer has is only deleted here."""
        if not s.linked or f not in s.files or not s.sync() or f not in s.files: return
        if not s.public(f) and D != 'erasing-private-text-sends-its-number':
            i = s.w.note(s, 'erase-here', f)
            for k in [k for k in s.rows_ if k[0] == s.here and text(k[1]) == text(f)]:      # what it ended about the same words stays; that holds no text
                s.rows_[k].update(tag=None, labels={}, before=False); s.rows_[k]['log'].add(i)
                if not s.rows_[k]['ended']: del s.rows_[k]
            s.refresh(); return
        i = s.w.note(s, 'erase', f); m = s.number(); s.w.mark[m] = i; s.w.sent_number.add(text(f))
        if D == 'erasure-sent-later': s.pending.append((text(f), m)); return
        s.post(text(f), m); s.sync()
    def post(s, t, m):
        if D == 'one-mark-per-text': s.cloud.marks[t] = {m}
        else: s.cloud.marks.setdefault(t, set()).add(m)
        s.cloud.raw = {f for f in s.cloud.raw if text(f) != t}
    # -- sync
    def sync(s, die=False, online=True):
        c = s.cloud
        if not s.linked or not online or s.w.offline == s.me: return False
        if s.pending and random.random() < .3: [s.post(t, m) for t, m in s.pending]; s.pending = []
        for t, m in c.marks.items():
            if D == 'one-mark-per-text': s.marks[t] = set(m)
            else: s.marks.setdefault(t, set()).update(m)
        for t, m in s.marks.items():                          # what this computer knows and this cloud does not
            if D != 'marks-stay-behind' and not (D == 'one-mark-per-text' and t in c.marks): c.marks.setdefault(t, set()).update(m); c.raw = {f for f in c.raw if text(f) != t}
        if D != 'dead-rows-stay':
            for k in [k for k, r in c.rows.items() if not alive(r, k[1], c.marks)]: del c.rows[k]
        for k in [k for k, r in s.rows_.items() if not alive(r, k[1], s.marks) and not (D == 'marks-spare-private' and k[0] == s.here)]: del s.rows_[k]; s.dirty.discard(k)
        old = not s.lost and any(k[0] == s.id and (k not in s.rows_ or r['n'] > s.rows_[k]['n']) for k, r in c.rows.items())
        if s.lost and D != 'lost-copy-keeps-its-column' or old and D != 'restored-folder-goes-on':
            # no copy of my column, or an older one than I sent: go on in a new column, as in a first connection
            s.unknown = dict(s.files) if D != 'lost-copy-forgets-files' else {}; s.retired.append(s.id); s.new_column(s.name)
            for k in sorted(s.dirty) if D != 'unsent-rows-stay-behind' else ():                       # what was not sent yet goes along, with its tags
                s.rows_[s.id, k[1]] = dict(s.rows_.pop(k), n=1); s.dirty.discard(k); s.dirty.add((s.id, k[1]))
        s.lost = False
        for k, a in c.about.items():
            if k not in s.about or newer(a, s.about[k]): s.about[k] = dict(a)
        for k, r in c.rows.items():
            if k not in s.rows_ or newer(r, s.rows_[k]) or (D == 'older-copy-wins' and k[0] != s.id): s.rows_[k] = copy(r)
        s.w.deliver(s, {i for r in s.rows_.values() for i in r['log']} | {s.w.mark[m] for t in s.marks for m in s.marks[t]} | {a['log'] for a in s.about.values() if 'log' in a})
        s.refresh()                                           # received; sending may still break off
        for k, a in sorted(s.about.items()):
            if k not in c.about or newer(a, c.about[k]): c.about[k] = dict(a)
        for k in sorted(s.rows_):
            r = s.rows_[k]
            if k[0] == s.here or D == 'only-my-column-moves' and k[0] != s.id: continue
            if k in c.rows and not (newer(r, c.rows[k]) or D == 'older-copy-wins'): continue
            if D == 'tags-taken-when-sending' and k[0] == s.id: r['ended'] = {g: tags | {x['tag'] for q, x in c.rows.items() if q[1] == k[1] and x['tag']} for g, tags in r['ended'].items()}
            c.rows[k] = copy(r); c.raw.add(k[1]); c.log |= r['log']
            if die and random.random() < .4: return False     # sent, but the answer never came
        s.dirty = set()
        if s.unknown is not None: f, s.unknown = s.unknown, None; s.join({g: st for g, st in f.items() if not s.public(g)})
        return True
    def link(s):
        """First connection: only what is current here goes up."""
        here = dict(s.files); s.linked = True; s.sync(); s.w.note(s, 'link', ''); s.join({f: st for f, st in here.items() if f not in s.own}); [s.say(f, private=True, anyway=True) for f in sorted(s.own) if here.get(f) == 'on']
    def join(s, files):                                       # also an import and old files
        for f, st in sorted(files.items()):
            if s.private(f): continue
            if st != 'on':
                if D == 'first-connection-sends-forgotten' and s.public(f): seen = s.tags(f); r = s.row(f); r['ended']['forgot'] = seen
                continue
            if s.marks.get(text(f)) and D != 'old-files-beat-marks': continue
            if s.rows_.get((s.id, f), NEW())['tag']: continue
            if D == 'first-connection-skips-ended' and f in s.files and s.files[f] != 'on': continue
            s.say(f, before=True)
        s.refresh(); s.sync()
    def rename(s, new, also=()):                              # one row changes: the heading of the column
        if not s.linked or not (s.sync() or D == 'renames-without-receiving'): return False
        s.w.previews.append((set(s.w.past[s.me]), {i for r in s.cloud.rows.values() for i in r['log']}))
        for i in [s.id, *also]:
            j = s.w.note(s, 'name', new, column=i); s.about[i] = {'n': s.about[i]['n'] + 1, 'name': new, 'log': j}
        s.name_ = new; s.refresh(); s.sync(); return True
    def lose_copy(s):
        if s.linked: s.rows_ = {k: r for k, r in s.rows_.items() if k[0] == s.here or k in s.dirty}; s.marks = {} if D == 'lost-copy-forgets-marks' else s.marks; s.about = {k: a for k, a in s.about.items() if k == s.id or k in s.retired}; s.lost = True; s.w.forget(s)
    def change_cloud(s, new): s.sync() if random.random() < .7 else None; s.cloud = new; s.sync()

# ------------------------------------------------------------------ history and judge

class World:
    def __init__(s): s.events, s.past, s.holder, s.mark, s.people, s.columns, s.tags, s.offline, s.sent_number, s.previews = [], {}, {}, {}, 0, 0, 0, None, set(), []
    def note(s, p, do, f, by=None, key=None, value=None, before=False, private=False, column=None):
        i = len(s.events); past = set(s.past[p.me])
        s.events.append(dict(i=i, who=p.me, column=column or getattr(p, 'id', None), do=do, f=f, by=by, key=key, value=value, before=before, private=private, past=past, linked=p.linked or do == 'name'))
        s.events[i]['shown'] = {j for j in past if s.project(s.events[j]['column'], past | {i}) == s.project(s.events[i]['column'], past | {i})}      # a command speaks about the project on the screen
        s.past[p.me].add(i); return i
    def forget(s, p):
        """A computer that lost its copy knows only what it has not sent yet, and what never leaves it."""
        s.past[p.me] = {i for r in p.rows_.values() for i in r['log']} | {a['log'] for a in p.about.values()} | {s.mark[m] for t in p.marks for m in p.marks[t]}
    def deliver(s, p, i): s.past[p.me] |= i
    def project(s, column, known):
        """The name of a column as far as `known` tells. Renamed twice at once: every computer must agree, whichever it is."""
        e = [s.events[j] for j in known if s.events[j]['do'] == 'name' and s.events[j]['column'] == column]
        return max(e, key=lambda e: e['i'])['f'] if e else 'app'

class Freed:
    """Whether a private command was released later. An ending goes along only when its reason may be known too."""
    def __init__(s, w): s.w, s.by = w, {}
    def __call__(s, e):
        if (e['who'], e['by']) in s.by: return True
        r = s.by.get((e['who'], e['f']))
        if r is None or r['i'] < e['i']: return False
        told = {i for i in r['past'] if s.w.events[i]['do'] == 'erase' and e['by'] and '/' in e['by'] and text(s.w.events[i]['f']) == text(e['by'])}
        return e['do'] != 'end' or e['by'] == 'forgot' or any(told <= x['past'] and x['f'] == e['by'] and (x['do'] == 'say' and x['linked'] and not x['private'] or x['do'] == 'release') for x in map(s.w.events.__getitem__, r['past']))

def promise(w, p, known, name_of):
    """What the screen of `p` must show, given the commands it knows. Fact -> (current?, replaced by, labels)."""
    ev = [w.events[i] for i in sorted(known)]; free = Freed(w)
    for e in ev:
        if e['do'] == 'release': free.by[e['who'], e['f']] = e
    mine = lambda e: not e['private'] or e['who'] == p.me or free(e)
    ev = [e for e in ev if e['linked'] and mine(e) and name_of(e['column']) == name_of(p.id)]
    freed = lambda e: free(e)
    gone = {}
    for i in known:
        e = w.events[i]
        if e['do'] == 'erase': gone.setdefault(text(e['f']), set()).add(i)
    local = [e for e in ev if e['do'] == 'erase-here' and e['who'] == p.me]
    fine = lambda e: gone.get(text(e['f']), set()) <= e['past'] and not any(text(x['f']) == text(e['f']) and x['i'] > e['i'] and e['do'] != 'end' and e['private'] and e['who'] == p.me and not freed(e) for x in local)
    says, ends, labels = {}, {}, {}
    for e in ev:
        if e['do'] not in ('say', 'end', 'label') or not fine(e): continue
        if e['do'] == 'say':
            says.setdefault(e['f'], []).append(e)
        if e['do'] == 'end': ends.setdefault(e['f'], []).append(e)
        if e['do'] == 'label': labels.setdefault((e['f'], e['key']), []).append(e)
    out = {}
    for f, ss in says.items():
        es = [e for e in ends.get(f, []) if e['by'] == 'forgot' or e['by'] in says and e['by'] != f]
        good, saw = {e['by'] for e in es}, {i for e in es for i in e['shown']}
        newest = [s for s in ss if not any(o['who'] == s['who'] and o['i'] > s['i'] and s['i'] in o['past'] and (s['before'] or not o['before']) for o in ss)]
        on = not good or any(s['i'] not in saw and not s['before'] for s in newest)
        ls = {}
        for key in ('date', 'pin'):
            l = labels.get((f, key), []); l = [x for x in l if not any(x['i'] in o['shown'] for o in l)]
            if l: ls[key] = {max(x['value'] for x in l)} if key == 'date' else {x['value'] for x in l}
        out[f] = (on, set(good), ls, any(s['before'] and not any(o['who'] == s['who'] and not o['before'] for o in ss) for s in newest))
    return out

def in_ring(f, p):
    """Whether no reason leads on to a current or forgotten fact, and one leads back to f."""
    seen, todo = set(), [f]
    while todo:
        g = todo.pop()
        if g in seen: continue
        seen.add(g)
        if 'forgot' in p[g][1] or g != f and p[g][0]: return False
        todo += list(p[g][1])
    return any(f in p[g][1] for g in seen)

def look(w, p, name_of=None):
    """Judge one screen now."""
    if not p.linked or p.lost: return set()
    known = w.past[p.me]; name_of = name_of or (lambda c: w.project(c, known)); want = promise(w, p, known, name_of); seen = p.files; bad = set()
    for f, st in seen.items():
        if f not in want: bad.add('shows what nobody here said'); continue
        if st == 'on' and not want[f][0] and not in_ring(f, want): bad.add('an ended fact is back')
        if want[f][0] and st != 'on': bad.add('a current fact is ended')
        path, g = set(), f
        while seen.get(g) not in ('on', 'forgot', None) and g not in path: path.add(g); g = seen[g]
        if g in path or seen.get(g) is None: bad.add('replaced by nothing')
    if any(f not in seen for f in want if want[f][0]): bad.add('a fact disappeared')      # an ended one is not shown anyway
    for f, (_, got) in view(p.rows(), p.marks).items():
        for key, allowed in want.get(f, (0, 0, {}))[2].items():
            if got.get(key) not in allowed: bad.add('a newer date or pin is ignored')
    for f, r in p.rows():
        if f in want and r['tag'] and want[f][3] and not any(x['before'] for g, x in p.rows() if g == f): bad.add('an unknown author is not listed')
    return bad

def judge(w, pcs, when=''):
    bad = set().union(*(look(w, p) for p in pcs))
    for a in pcs:
        for b in pcs:
            if a.name != b.name or not (a.linked and b.linked): continue
            va, vb = ({f: x for f, x in view([(k[1], r) for k, r in p.rows_.items() if k[0] > 0 and p.about.get(k[0], {}).get('name') == p.name], p.marks).items()} for p in (a, b))
            if va != vb: bad.add('screens differ')
        for k in set(a.about) & set(pcs[0].about):
            if a.about[k]['name'] != pcs[0].about[k]['name']: bad.add('screens differ')
    for c in {id(p.cloud): p.cloud for p in pcs}.values():
        secret = {e['f'] for e in w.events if e['private'] and e['do'] == 'say'} - {e['f'] for e in w.events if e['do'] == 'release' or e['do'] == 'say' and not e['private']}
        if secret & (c.raw | {k[1] for k in c.rows}) or any(set(r['ended']) & secret for r in c.rows.values()) or {text(f) for f in secret} & (w.sent_number - {text(e['f']) for e in w.events if e['do'] == 'say' and not e['private'] or e['do'] == 'release'}): bad.add('private knowledge was sent')
        for (col, f), r in c.rows.items():
            marks = {w.events[i]['i'] for i in range(len(w.events)) if w.events[i]['do'] == 'erase' and text(w.events[i]['f']) == text(f)}
            if marks and not any(e['who'] == w.holder[col] and e['f'] == f and marks <= e['past'] for e in w.events): bad.add('erased text is in the cloud')
    if any(not cloud <= past for past, cloud in w.previews): bad.add('renamed without a true preview')
    return {when + b for b in bad}

def settle(pcs):
    for _ in range(4): [p.sync() for p in pcs]

def run(seed):
    random.seed(seed); w = World(); cloud = newest = Cloud(); pcs = [PC(w, t, cloud) for t in random.choice(['PP', 'PPP', 'PQ', 'PPQ', 'PQQ', 'PPQQ'])]; n = 0; bad = set(); late = {k: random.randrange(4, 24) for k in range(4)}
    for step in range(70):
        p = random.choice(pcs); r = random.random(); cur = p.current(); w.offline = p.me if random.random() < .3 else None
        labels = {k: v for k, v in (('date', random.choice([FAR, random.randrange(100)])), ('pin', random.randrange(100))) if random.random() < .25}
        if step in late.values():
            q = [q for k, q in enumerate(pcs) if late[k] == step and not q.linked]
            for q in q: w.offline = None; q.link()
            continue
        try:
            if r < .22:
                n += 1; f = 't%d/%s%d' % (random.randrange(3), p.truth, n) if random.random() < .75 else 't%d/same%d' % (random.randrange(2), random.randrange(2))
                old = random.choice(cur) if cur and random.random() < .45 else None
                p.say(f, labels, private=random.random() < .15); old and old != f and p.end(old, f)
            elif r < .29 and len(cur) > 1: p.end(*random.sample(cur, 2))
            elif r < .34 and cur: p.end(random.choice(cur), 'forgot')
            elif r < .38 and cur: p.say(random.choice(cur), labels)
            elif r < .42 and cur and p.linked: p.label(random.choice(cur), random.choice(['date', 'pin']), random.randrange(100))
            elif r < .45 and cur: p.erase(random.choice(cur))
            elif r < .47 and p.linked: x = [k[1] for k in p.rows_ if k[0] == p.here and p.rows_[k]['tag']]; x and p.release(random.choice(sorted(x)))
            elif r < .48 and cur: p.say(random.choice(cur), private=True)
            elif r < .50: p.backup = {f: s for f, s in p.files.items() if not p.private(f)}
            elif r < .52 and p.linked and not p.lost and getattr(p, 'backup', None): w.offline = None; p.sync(); p.join(dict(p.backup))        # an import of old knowledge
            elif r < .54: p.lose_copy()
            elif r < .55 and p.linked and not p.lost: p.whole = (p.id, {k: copy(x) for k, x in p.rows_.items() if k[0] > 0}, dict((k, dict(a)) for k, a in p.about.items()), {t: set(m) for t, m in p.marks.items()})
            elif r < .56 and getattr(p, 'whole', None) and not p.dirty and not p.pending:                                                     # an old copy of the whole folder comes back
                i, rows, about, marks = p.whole; keep = {k: x for k, x in p.rows_.items() if k[0] == p.here}; p.whole = None
                if i == p.id: p.rows_, p.about, p.marks, p.lost = {**rows, **keep}, about, marks, False; p.name_ = about[i]['name']; w.offline = None; p.refresh(); p.sync()
            elif r < .57 and p.linked and not p.dirty and not p.pending and not p.lost:                                                       # reinstalled
                files = dict(getattr(p, 'backup', {})) if random.random() < .5 else {}
                q = PC(w, p.truth, p.cloud, p.name); q.retired = p.retired + [p.id]; q.files = files; pcs[pcs.index(p)] = q; w.offline = None; q.link()
            elif r < .58 and newest is cloud and p.linked: newest = Cloud(); w.offline = None; p.change_cloud(newest)
            elif r < .61 and p.linked and p.cloud is not newest: w.offline = None; p.change_cloud(newest)
            elif r < .62 and p.retired and p.linked: w.offline = None; old = [i for i in p.retired if i in p.about]; old and p.rename(p.name, also=[random.choice(old)])
            elif r < .67: w.offline = None; p.sync(die=True)
            elif r < .68 and p.linked: p.files = {f: s for f, s in p.files.items() if random.random() < .5}; p.refresh()
            else: w.offline = None; p.sync()
        except Refused: pass
        if D != 'erasure-sent-later': bad |= {'at once: ' + b for b in look(w, p)}
    w.offline = None
    for p in pcs: p.linked or p.link()
    for p in pcs: p.cloud is newest or p.change_cloud(newest)
    while any(p.pending for p in pcs): [p.sync() for p in pcs]
    settle(pcs); bad |= judge(w, pcs)
    movers = [p for p in pcs if p.truth == 'Q'] if len({p.truth for p in pcs}) > 1 else pcs
    for p in movers:
        p.rename('new', also=[i for i in p.retired if i in p.about]); cur = p.current()
        if cur and random.random() < .5: p.end(random.choice(cur), 'forgot')
        bad |= {'at once: ' + b for b in look(w, p)}; [q.sync() for q in pcs if random.random() < .5]
    settle(pcs); bad |= judge(w, pcs, 'after a rename: ')
    snap = lambda: str(sorted((k, plain(r)) for k, r in newest.rows.items()))
    a = snap(); settle(pcs)
    if a != snap(): bad.add('never settles')
    return bad

DEFECTS = ['tags-taken-when-sending', 'old-files-beat-marks', 'old-files-beat-endings', 'marks-stay-behind', 'dead-rows-stay', 'first-connection-sends-forgotten',
           'first-connection-skips-ended', 'older-copy-wins', 'ties-stay', 'only-my-column-moves', 'erasure-sent-later', 'one-mark-per-text', 'unsent-rows-stay-behind', 'labels-without-number',
           'private-after-sending', 'private-ending-is-sent', 'private-ending-covers-all', 'marks-spare-private', 'erasing-private-text-sends-its-number',
           'replacing-ends-nothing', 'ring', 'no-replacement-check', 'writes-without-a-copy', 'restored-folder-goes-on',
           'screen-waits-for-sync', 'before-not-noted', 'renames-without-receiving', 'release-takes-others-along', 'lost-copy-forgets-files', 'lost-copy-keeps-its-column', 'lost-copy-forgets-marks', 'my-older-tag-stays']

def many(a, b):
    hits, k = {}, 0
    for s in range(a, b):
        x = run(s)
        if x: k += 1; [hits.setdefault(y, s) for y in sorted(x)]
    return k, hits

if __name__ == '__main__':
    if sys.argv[1] == 'defects':
        n = sys.argv[2] if len(sys.argv) > 2 else '1500'
        go = {d: (subprocess.Popen([sys.executable, __file__, '0', n, d], stdout=subprocess.PIPE, text=True), subprocess.Popen([sys.executable, 'fixed.py', d], stdout=subprocess.PIPE, text=True)) for d in DEFECTS}
        missed = 0
        for d, (a, b) in go.items():
            r, f = a.communicate()[0], b.communicate()[0].count('FAIL'); found = ', 0 violating' not in r and r != ''; missed += not (found or f); print('%-42s %s | fixed orders: %d' % (d, r.split('orders,')[-1].strip()[:90] if found else 'NOT FOUND by random orders', f))
        print('missed:', missed); sys.exit(bool(missed))
    D = sys.argv[3] if len(sys.argv) > 3 else ''
    a, b = int(sys.argv[1]), int(sys.argv[2]); k, hits = many(a, b); print(D or 'rules', b - a, 'orders,', k, 'violating', hits)
