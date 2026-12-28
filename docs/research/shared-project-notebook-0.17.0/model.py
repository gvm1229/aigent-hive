"""Model of "one notebook per project name" (ADR-0038). Not product code: it only shows whether the
rules hold when computers do things in any order.

Usage: model.py FIRST LAST [STAGE] [DEFECT ...]
STAGE is the last merged PR on every computer: 0 P0, 1 P1, 2 P2 and P3 with the switch off, 3 P4
(default). Some computers start older; -1 is test.39, which sends every mark unchecked. A run that
needs too much work, or still sends when nothing changed, is reported as "does not settle".
"""
import collections, copy, functools, hashlib, random, sys, time

import table

TABLE = table.load()                # what to do with one project fact
BUG = set()
LEFT = ()                           # a row whose project left this notebook; None is deleted for good
LIVE = "on"                       # other states: "sup" replaced, "dep" moved, "gone" forgotten


def digest(*a): return hashlib.sha256(repr(a).encode()).hexdigest()[:12]
@functools.lru_cache(None)
def swap(coll, i): return i if coll == "G" else "%012x" % (int(i, 16) ^ int(digest("mask", coll), 16))


class Crash(Exception): pass
class Bad(Exception): pass


class Fact:
    __slots__ = ("id", "c", "k", "t", "sup", "st", "rep", "keep")

    def __init__(s, c, k, t, sup=(), keep=False):
        s.c, s.k, s.t, s.sup, s.keep, s.st, s.rep = c, k, t, tuple(sorted(sup)), keep, LIVE, None
        s.id = digest(c, k, t, s.sup)

    def but(s, **new):
        n = copy.copy(s)
        for name, value in new.items(): setattr(n, name, value)
        return n

    def live(s): return s.st == LIVE

    def out(s):
        """The form the cloud holds: no collection, and identifiers without the folder path."""
        m = lambda i: swap(s.c, i)
        return (m(s.id), s.k, s.t, tuple(sorted(map(m, s.sup))), s.st, m(s.rep) if s.rep else None)


def inward(c, b):
    """The same bytes, written back for the collection `c` of this computer."""
    m = lambda i: swap(c, i)
    x = Fact.__new__(Fact)
    x.id, x.c, x.k, x.t, x.sup, x.st, x.rep, x.keep = m(b[0]), c, b[1], b[2], tuple(sorted(map(m, b[3]))), b[4], m(b[5]) if b[5] else None, False
    if "not-turned-back" in BUG and c != "G": x.id = b[0]
    return x


class Cloud:
    def __init__(s, w): s.w, s.v, s.it = w, 0, {}

    def push(s, p, b, base, q):
        if s.it.get(p, (0,))[0] != base: return None
        w = s.w
        if p[0] == "page" or str(p[1]).startswith("I-"): raise Bad("path number or project page sent")
        if p[1] != "G":
            if q.stage < 3 or q.consent != "yes": raise Bad("project knowledge sent without a yes")
        if p[0] == "c" and b is None:
            old = s.it.get(p, (0, None))[1]
            if p[1] != "G" and p[2] not in w.erased and p[2] not in q.ers and not any(z[2] == p[2] and v[1] is None for z, v in s.it.items() if z[0] == "c") or p[1] == "G" and old and old[2] not in w.expired: raise Bad("deletion sent for a fact nobody deleted")
        if p[0] == "c" and b and b[4] in ("sup", "dep") and b[5] and q.stage >= 0:
            same = [v for z, (_, v) in s.it.items() if z[:2] == p[:2] and z != p and (z[2] == b[5] or v and v[1] == b[1] and v[4] in (LIVE, "gone"))]
            home = {x.out()[0]: x.out() for x in q.facts[next((c for c, n in q.num.items() if p[1] == n), "G")].values()}; i, seen = b[5], set()
            while i and i not in seen and not same: seen.add(i); same = ("c", p[1], i) in s.it; i = home[i][5] if i in home else None
            if b[4] == "dep" or not same: raise Bad("a mark sent before its replacement")
        s.v += 1; s.it[p] = (s.v, b)
        if p[0] == "c" and b: w.ever[w.clouds.index(s), p[1], p[2]] = b[1:3]
        return s.v

    def rows(s):
        """Everything in the cloud: {notebook: {number: (version, content)}}."""
        d = collections.defaultdict(dict)
        for p, v in s.it.items():
            if p[0] == "c": d[p[1]][p[2]] = v
        return d


class World:
    def __init__(s, n):
        s.clouds = [Cloud(s), Cloud(s)]; s.tok = s.rand = 0
        s.keptt = set(); s.expired = set(); s.ever = {}; s.public = set(); s.retired = set(); s.answered = set(); s.acted = set()
        s.repo = {}                           # which projects a text belongs to; only the checks look here
        s.mixed = False; s.erased = set(); s.erasedt = set(); s.unsure = set(); s.told = {}; s.ownret = set(); s.clock = s.work = 0; s.lifted = {}
        s.pc = [PC(s, i) for i in range(n)]

    def newtok(s): s.tok += 1; return "t%d" % s.tok


class PC:
    def __init__(s, w, i):
        s.w, s.i, s.stage, s.consent = w, i, 3, "yes"
        s.facts = {"G": {}}; s.reg = {"G"}; s.folders = {}
        # What one folder remembers. name: which notebook. said/ended: what this computer stated or ended itself.
        # marked: what it ended in the notebook. leaving: the notebook a wrong link is taken out of.
        s.num = {}; s.name = {}; s.root = {}; s.same = set(); s.leaving = {}; s.numbad = False
        s.said = set(); s.ended = set(); s.marked = set(); s.ers = set()
        s.picked = {}                                           # an answer that took a text of others: which one
        s.apart = collections.defaultdict(dict)                 # knowledge of the other project, kept aside
        s.cloud = 0; s.held = set(); s.open = s.merge = s.heldfile = False; s.allow = set()
        s.unread = set(); s.page = None; s.bk = None; s.synced = 0; s.dead = {}; s.did = set(); s.old = False; s.conf = {}; s.answer = {}
        s.new_state()

    def new_state(s): s.last = 0; s.base = {}; s.held = set(); s.fresh = True; s.conf = {}; s.wait = {}; s.answer = {}; s.groups = {}; s.tomb = {}

    # ---- what the user sees and does here
    def current(s, c): return [x for x in s.facts.get(c, {}).values() if x.live() and x.t not in s.w.expired]
    def shown(s, c): return {(x.k, x.t) for x in s.current(c)}

    def public(s, x):
        n = s.top(x.c)
        b = n and s.base.get(("c", n, swap(x.c, x.id)))
        return bool(b and b[1])

    def top(s, c): return "G" if c == "G" else s.num.get(c)
    def repo(s, c): return s.folders.get(c[2:])

    def inherits(s, targets, t):
        if s.stage < 1 or "no-inherit-keep" in BUG: return False
        plain = [x for x in targets if not x.keep and ("unmarked-is-public" in BUG or s.public(x))]
        return any(x.keep for x in targets) and not any(x.t == t for x in plain)

    def taken_back(s, x):
        z = [x]                                                     # with everything it had replaced itself
        for y in z: s.w.ownret.add((s.repo(x.c), y.t)); z += [q for q in s.facts[x.c].values() if q.id in y.sup and q not in z]

    def retire(s, x, st, rep=None, own=True, ours=True):
        if own: s.taken_back(x)
        if ours and "ended-not-noted" not in BUG: s.ended.add((x.c, x.id))
        s.facts[x.c][x.id] = x.but(st=st, rep=rep); s.w.retired.add(x.t); s.dead[x.c, x.id] = s.synced; s.did.add((x.c, x.id)); s.w.acted.add((x.c == "G", swap(x.c, x.id)))

    def lift(s, c, i):
        s.ended.discard((c, i))
        s.w.lifted[c == "G", swap(c, i)] = s.w.clock
        for q in s.w.pc: q.dead = {z: v for z, v in q.dead.items() if swap(*z) != swap(c, i)}

    def write(s, c, k, t):
        s.reg.add(c); d = s.facts.setdefault(c, {})
        same = [x for x in d.values() if x.k == k and x.live()]
        mine = "said-again-not-mine" not in BUG
        if any(x.t == t for x in same) and all(x.t == t for x in same):
            if mine: s.said |= {(c, x.id) for x in same}         # known already, but the user said it here too
            for x in same: s.taken_back(x); s.w.told.pop((s.i, c, x.t), None)
            return
        back = next((x for x in d.values() if x.k == k and x.t == t and x.st == "gone"), None)
        if back and not same:
            d[back.id] = back.but(st=LIVE); s.w.retired.discard(t); s.said.add((c, back.id))
            s.lift(c, back.id)
            return
        n = Fact(c, k, t, [x.id for x in same], s.inherits(same, t))
        while n.id in d: n = Fact(c, k, t, n.sup + (n.id,), n.keep)
        if mine: s.said.add((c, n.id))
        s.ers.discard(swap(c, n.id)); s.w.erased.discard(swap(c, n.id)); s.lift(c, n.id); s.apart[c].pop(n.id, None)
        for x in same: s.retire(x, "sup", n.id)
        d[n.id] = n; s.w.retired.discard(t)
        if s.stage > 0 and any(x.keep for x in same) and t not in s.w.public: s.w.keptt.add(t)

    def forget(s, c, k):
        for x in list(s.facts.get(c, {}).values()):
            if x.k == k and x.live():
                s.retire(x, "gone")
                if "forgets-one-twin" in BUG: break

    def settle(s, k, v, win):
        n = Fact(win.c, k, win.t, [x.id for x in v], s.inherits(v, win.t))
        ours = (win.c, win.id) in s.said or win.c not in s.name
        of = s.w.repo.get(win.t, {s.repo(win.c)}); strange = s.repo(win.c) not in of or len(of) > 1 and not ours
        for x in v:
            s.retire(x, "sup", n.id, not strange or len(of) > 1, ours or (x.c, x.id) not in s.said or "their-answer-is-mine" in BUG)
            if not ours: s.dead.pop((x.c, x.id), None)
            if strange and x is not win: s.w.retired.discard(x.t)
        # The choice of a text of the other project is not a statement of this one.
        if ours or "their-answer-is-mine" in BUG: s.said.add((n.c, n.id))
        else: s.picked[n.c, n.id] = win.id
        s.facts[win.c][n.id] = n; s.w.retired.discard(win.t); return n

    def tidy(s, c):
        """What scan and optimize do today with exact copies: all but one are marked as replaced. In a project
        that shares a notebook the design does not do this; the screen shows them as one."""
        if s.num.get(c) and "copies-are-joined" not in BUG and "copies-are-joined-by-inner-number" not in BUG: return
        g = collections.defaultdict(list)
        for x in s.current(c):
            if not x.keep: g[x.k, x.t].append(x)
        for v in g.values():
            v.sort(key=lambda x: x.id if "copies-are-joined-by-inner-number" in BUG else swap(c, x.id))
            for x in v[1:]: s.facts[c][x.id] = x.but(st="sup", rep=v[0].id); s.did.add((c, x.id))

    def erase(s, x):
        """The user deletes one project fact for good, with its exact copies in this folder."""
        s.taken_back(x)
        for y in list(s.facts[x.c].values()):
            if y.t == x.t and not y.keep:
                i = swap(x.c, y.id); del s.facts[x.c][y.id]; s.apart[x.c].pop(y.id, None)
                if "erase-only-here" not in BUG: s.ers.add(i)
                s.said.discard((x.c, y.id))
                s.w.erased.add(i); s.w.acted.add((False, i)); s.did.add((x.c, y.id))

    def promote(s, x):
        n = Fact("G", "promoted." + x.t, x.t, keep=x.keep and "promote-drops-mark" not in BUG)
        s.facts["G"].setdefault(n.id, n)

    def send_all(s):
        for z in sorted(s.held):
            x = s.facts.get(z[0], {}).get(z[1])
            if z[0] != "G" and s.stage < 3: continue
            if x and x.keep and "upload-unmarks" not in BUG: continue
            if x and x.keep: s.facts[z[0]][z[1]] = x.but(keep=False)
            elif x: s.w.keptt.discard(x.t)
            s.allow.add(z); s.held.discard(z)
        s.open = False

    # ---- which notebook (P2, P3): the name decides
    def call(s, c): return s.name.get(c) or c.split("/")[-1].removeprefix("I-")        # the name, never the path

    def connect(s, c, cl):
        """The notebook of this name, unless its repository is clearly another one: then the user is asked first."""
        n = "N:" + s.call(c); r = cl.it.get(("rec", n), (0, frozenset()))[1]; mine = s.root.get(c)
        if any(v == n for d, v in s.num.items() if d != c): return None                    # one folder of a computer per name
        if mine and r and mine not in r and c not in s.same and "no-question" not in BUG: return None
        return n

    def rename(s, c, name, wrong=False):
        """One command. Another name: this folder goes to that notebook with everything it has.
        `wrong`: it was another project all the time; it takes along only what is its own."""
        if s.num.get(c) == "N:" + name: return
        if wrong and s.num.get(c): s.leaving[c] = s.num[c]
        else:
            rows = s.w.clouds[s.cloud].rows()["N:" + name]
            for i in [i for i in s.apart[c] if (rows.get(swap(c, i)) or (0, None))[1]]:      # back again: as it was here
                s.facts.setdefault(c, {}).setdefault(i, s.apart[c].pop(i))
        s.name[c] = name; s.num.pop(c, None); s.same.discard(c)

    def ends_at(s, x, all, good):
        """The first fact in the chain of replacements of `x` that `good` accepts, or nothing."""
        seen = set()
        while x and x.st == "sup" and x.rep and x.id not in seen:
            seen.add(x.id)
            if x.rep in all and good(x.rep): return x.rep
            x = all.get(x.rep)

    def settled(s, x, all, good):
        """`x` stays replaced when its chain ends at something that stays, and then points right there."""
        z = s.ends_at(x, all, good)
        return s.unretire(x) if not z else x if z == x.rep else x.but(rep=z)

    def unretire(s, x): s.dead.pop((x.c, x.id), None); return x.but(st=LIVE, rep=None)

    def own_view(s, c, all):
        """What this computer stated, in the state this computer gave it."""
        d = {i: x for i, x in all.items() if (c, i) in s.said}
        if "undo-keeps-their-marks" in BUG: return d
        return {i: x if x.live() or (c, i) in s.ended else s.settled(x, all, lambda q: (c, q) in s.said) for i, x in d.items()}

    def leave(s, c, rows, step):
        """Take a wrong link apart. Only this computer works; the others receive it like any other change."""
        old = s.leaving[c]; cl = s.w.clouds[s.cloud]
        mine = {y.id: y for _, b in rows[old].values() if b for y in [inward(c, b)]} | s.facts.get(c, {})
        for i, x in sorted(mine.items()):
            j = swap(c, i); r = rows[old].get(j); did = (c, i) in s.marked
            if not r or not r[1] or "leaves-its-knowledge" in BUG: continue
            if (c, i) in s.said or (c, i) in s.picked: cl.push(("c", old, j), LEFT, r[0], s); step()
            elif did and r[1][4] != LIVE and r[1][4:] == x.out()[4:] and not s.ends_at(x, mine, lambda q: (c, q) not in s.said) and "leaves-its-marks" not in BUG:
                if x.st == "gone" and any(z != s and any(swap(*y) == j for y in z.ended) for z in s.w.pc): s.w.unsure.add(x.t)      # both had forgotten it: a stated limit
                cl.push(("c", old, j), r[1][:4] + (LIVE, None), r[0], s); step()
        out = s.own_view(c, mine)
        if "undo-takes-all" in BUG: out = mine
        s.apart[c].update({i: x for i, x in mine.items() if i not in out}); s.facts[c] = out; step()
        s.marked = {z for z in s.marked if z[0] != c}; del s.leaving[c]; step()

    def others_left(s, c, n, rows):
        """Knowledge whose project left the notebook goes aside, and what hung on it here is put right."""
        d = dict(s.facts.get(c, {})); gone = {}; all = s.apart[c] | d
        for i, x in s.apart[c].items():                             # stated by another computer of ours, and ended by this one
            r = rows[n].get(swap(c, i))
            if r and r[1] and r[1][4] == LIVE and not x.live() and (c, i) in s.ended and i not in d: d[i] = x; s.base["c", n, swap(c, i)] = r
        s.apart[c] = {i: x for i, x in s.apart[c].items() if (c, i) in s.picked or not (rows[n].get(swap(c, i)) or (0, None))[1]}        # it belongs here after all
        for i, x in list(d.items()):
            r = rows[n].get(swap(c, i))
            if (c, i) not in s.said and (r and r[1] == LEFT or i in s.apart[c] and not (r and r[1])): gone[i] = d.pop(i)
            elif (c, i) in s.said and r and r[1] == LEFT and not x.live() and (c, i) not in s.ended:
                d[i] = s.settled(x, all, lambda q: (c, q) in s.said)                              # they ended it, we did not
                if x.st == "gone": s.w.unsure.add(x.t)              # another one of ours may have: a stated limit
        away = {swap(c, i) for i in s.apart[c]} | {j for j, r in rows[n].items() if r[1] == LEFT}
        left = []
        while "keeps-their-text" not in BUG:                        # the user had chosen a text of theirs
            more = [i for z, i in s.picked if z == c and i not in left and (c, i) not in s.said and swap(c, s.picked[c, i]) in away]
            if not more: break
            for i in more:
                away.add(swap(c, i)); left.append(i)
                if i in d: gone[i] = d.pop(i)
        for i, x in d.items():
            if x.st == "sup" and x.rep and swap(c, x.rep) in away: d[i] = s.settled(x, all, lambda q: (c, q) in s.said or q in d)
        s.apart[c].update(gone); s.facts[c] = d
        return left

    # ---- P1: answers of test.39 move into the facts, and edits of a held fact wait too
    def migrate(s):
        if s.stage < 1: return s.held
        if not s.heldfile and not s.open and not s.merge and "held-lost-on-disconnect" not in BUG:
            for c, i in sorted(s.held):
                x = s.facts.get(c, {}).get(i)
                if c == "G" and x and not x.keep:
                    if x.live() and x.t not in s.w.answered: raise Bad("marked without an answer")
                    s.facts[c][i] = x.but(keep=True)
        s.heldfile = True
        while more := {(c, x.id) for c, d in s.facts.items() for x in d.values()
                       if any((c, q) in s.held for q in x.sup) and (c, x.id) not in s.held | s.allow and not s.public(x)}:
            s.held |= more
        return s.held

    # ---- one synchronization
    def sync(s, crash=None):
        n = [0]
        def step():
            n[0] += 1
            if crash is not None and n[0] >= crash: raise Crash
        for _ in range(4):
            if not s.round(step): break
        s.synced = s.w.clock

    def arrives(s, p, b, pulled, base, mine):
        """Whether the chain of replacements of `b` ends at a fact that is current or was ended by the user."""
        if b[4] not in ("sup", "dep") or not b[5] or "marks-taken-blindly" in BUG: return True
        near = {swap(x.c, x.id): x.out() for x in mine.values()}
        far = {q[2]: v[1] for q, v in pulled.items() if q[0] == "c" and q[1] == p[1]}
        i, seen = b[5], {p[2]}
        while i and b[4] != "dep":
            if i in seen: return False
            seen.add(i); y = far.get(i) or near.get(i)
            if y:
                if y[4] in (LIVE, "gone") or not y[5]: return True
                i = y[5]
            elif i in far or ("c", p[1], i) in base: return True
            else: i = next((q for d in (far, near) for q, v in sorted(d.items()) if v and i in v[3]), None)
        return False

    def round(s, step):
        w, cl = s.w, s.w.clouds[s.cloud]; again = False; filled = cl.v > 0
        w.work += 1
        if w.work > 2000: raise Bad("does not settle")
        if s.stage < 0 and any(p[0] == "rec" for p in cl.it): return False       # an unknown path stops test.39
        s.migrate()
        share = s.stage >= 3 and not s.numbad and (s.consent == "yes" or "no-first-question" in BUG)
        rows = cl.rows()
        if share:
            for c in sorted(s.leaving):
                if c in s.reg and c not in s.unread: s.leave(c, rows, step); s.last = 0; rows = cl.rows()
            for c in sorted(s.inner(p) for p in s.folders):
                if c in s.reg and not s.num.get(c) and c not in s.leaving:
                    n = s.connect(c, cl)
                    if not n: continue
                    p = ("rec", n); r = cl.it.get(p, (0, frozenset()))
                    if p not in cl.it or s.root.get(c) and s.root[c] not in r[1]: cl.push(p, r[1] | ({s.root[c]} if s.root.get(c) else set()), r[0], s); step()
                    if c not in s.name:                             # the first link: everything here is ours, as it is
                        s.said |= {(c, i) for i in s.facts.get(c, {})}; s.ended |= {(c, i) for i, x in s.facts.get(c, {}).items() if not x.live()}
                    s.num[c] = n; s.name[c] = s.call(c); step()
            for i in sorted(s.ers):
                tops = {n for c, n in s.num.items() if n}           # a sign also where the cloud never had it
                for n in sorted(set(rows) | tops):
                    r = rows[n].get(i) or (0, n in tops or None)
                    if n != "G" and r[1] is not None: cl.push(("c", n, i), None, r[0], s); step()
                if s.cloud == 0 and any(r.get(i) and r[i][1] is None for r in cl.rows().values()): s.ers.discard(i)       # it waits for its cloud
                step()
            rows = cl.rows()
            # A deletion counts for this number in every notebook, unless the fact was stated again later.
            last = {}
            for n, d in rows.items():
                if n != "G":
                    for i, (v, b) in d.items():
                        if b != LEFT: last[i] = max(last.get(i, (0, None)), (v, b is None))
            for i, (v, dead) in sorted(last.items()):
                if dead and "erased-comes-back" not in BUG:         # whoever sees it finishes it, also when that computer is gone
                    for n in sorted(rows):
                        r = rows[n].get(i)
                        if n != "G" and r and r[1]: rows[n][i] = (cl.push(("c", n, i), None, r[0], s), None); v = max(v, rows[n][i][0]); step()
                if dead and v > s.tomb.get(i, 0) and "erased-comes-back" not in BUG:
                    for c in [c for c in s.facts if c != "G"]:
                        x = s.facts[c].get(swap(c, i))
                        if x and not x.keep: s.facts[c] = {q: y for q, y in s.facts[c].items() if q != x.id}; s.did.add((c, x.id))
                        s.apart[c].pop(swap(c, i), None)
                    for d in (s.conf, s.wait):
                        for p in [p for p in d if p[2] == i and p[1] != "G"]: del d[p]
                    if not any(d.get(swap(c, i)) for c, d in s.facts.items() if c != "G"): s.tomb[i] = v
        groups = {"G": "G"} | ({n: c for c, n in s.num.items() if n} if share else {})
        ready = {}
        for n, c in groups.items():
            ready[n] = c == "G" or (c in s.reg and c not in s.unread)
            here = {swap(c, i) for i in s.facts.get(c, {})}
            gone = [p for p, b in s.base.items() if p[0] == "c" and p[1] == n and b[1] and p[2] not in here]
            if ready[n] and c != "G" and gone and "missing-means-deleted" not in BUG:
                for p in gone: del s.base[p]                       # a missing file is received again, never deleted
                s.last = 0
        # what the last run covered is in the same file as the base, so no order of writes matters
        new = {n for n, c in groups.items() if s.groups.get(n, (None,))[0] != c}
        if "base-of-another-folder" not in BUG: s.base = {p: b for p, b in s.base.items() if p[1] not in new}; s.conf = {p: b for p, b in s.conf.items() if p[1] not in new}; s.wait = {p: b for p, b in s.wait.items() if p[1] not in new}
        if (new or any(ready[n] and not s.groups[n][1] for n in groups if n not in new)) and "groups-not-compared" not in BUG: s.last = 0
        pulled = {p: v for p, v in cl.it.items() if v[0] > s.last}
        rows = cl.rows(); drop = []
        for n, c in sorted(groups.items()):
            if c != "G" and ready[n]: drop += [("c", n, swap(c, i)) for i in s.others_left(c, n, rows)]
        again = any(v[1] == LEFT for v in pulled.values())             # what hung on it is put right by the next round
        hold = s.fresh and filled and "no-hold-after-loss" not in BUG           # global knowledge only
        if s.fresh and filled: s.merge = True; step()
        base, conf, wait = dict(s.base), dict(s.conf), dict(s.wait)
        facts = {c: dict(d) for c, d in s.facts.items()}
        ups, held = [], set()
        for n, c in sorted(groups.items()):
            mine = facts.setdefault(c, {}) if c in s.reg or c == "G" else {}
            here = {swap(c, x.id): x for x in mine.values()}
            for i in sorted(set(here) | {p[2] for p in set(base) | set(pulled) | set(conf) | set(wait) if p[0] == "c" and p[1] == n}):
                p = ("c", n, i)
                if p in drop: continue
                x = here.get(i); key = (c, x.id if x else swap(c, i))
                if c != "G":
                    b = base.get(p, (0, None)); it = pulled.get(p) or conf.get(p) or wait.get(p) or b
                    cloud = "content" if it[1] else "deleted" if it[0] != b[0] else "none"
                    mark = "none"
                    if x and x.keep and "send-kept" not in BUG: mark = "kept"
                    elif x and key not in s.allow and key in s.held: mark = "held"
                    act = TABLE["present" if ready[n] and x else "absent" if ready[n] else "unreadable", bool(b[1]), cloud, mark]
                    if act == "skip":
                        if key in s.held: held.add(key)
                        continue
                    if act == "nothing":
                        if not x and not it[1] and it[0]: base[p] = it; conf.pop(p, None); wait.pop(p, None)
                        continue
                    if act == "hold": held.add(key); continue
                    if act == "send":
                        if it[0] != b[0]: base[p] = it              # seen; what is still to be sent is found again by the next run
                        ups.append((p, x.out(), it[0])); continue
                    if act == "receive-again" and "missing-means-deleted" not in BUG: raise AssertionError("its base is gone already")
                    if act == "receive" and it[1][2] in w.expired:
                        base[p] = (it[0], None)
                        continue     # its date has passed
                elif x and x.keep and "send-kept" not in BUG:      # nothing may be concluded
                    if key in s.held: held.add(key)
                    continue
                b = base.get(p, (0, None)); it = pulled.get(p) or conf.get(p) or wait.get(p) or b
                L, B, C = x.out() if x else None, b[1] or None, it[1] or None
                changed = it[0] != b[0] or bool(C and not b[0])
                def take():
                    if C is None: mine.pop(key[1], None)
                    else: y = inward(c, C); mine[y.id] = y
                    base[p] = (it[0], C)
                conf.pop(p, None); wait.pop(p, None)
                if L == C: base[p] = it; continue
                if c != "G" and L and C and LIVE not in (L[4], C[4]) and key in s.ended: base[p] = it; continue       # both ended it: each keeps its own reason
                if c != "G" and x and not x.live() and key not in s.ended and C and C[4] == LIVE and changed and b[0]: take(); continue      # received before a crash, not ended here
                if c != "G" and x and x.st == "sup" and key in s.ended and C and C[4] == LIVE and changed: base[p] = it; ups.append((p, L, it[0])); continue
                if x and x.live() and C and not s.arrives(p, C, pulled, base, mine) and s.stage >= 0:
                    wait[p] = it; continue                          # a mark whose replacement did not come
                if L == B: take(); continue
                if not changed:
                    if x and it[0] == 0 and key not in s.allow and (hold or key in s.held): held.add(key)
                    else: ups.append((p, L, it[0]))
                    continue
                first = c != "G" and not b[0]                       # this folder never agreed with this notebook on it
                if first and x and C and {L[4], C[4]} == {LIVE, "sup"}:
                    if C[4] == "sup": take()                        # it arrives, or it would wait above
                    elif s.arrives(p, L, pulled, base, mine): ups.append((p, L, it[0]))
                    else: conf[p] = it
                    if p not in conf: continue
                if x and C and L[:4] == C[:4] and not (first and "first-forget-wins" not in BUG) and "gone" in (L[4], C[4]) and LIVE in (L[4], C[4]):
                    # only the "forgotten" label differs, and that one wins
                    base[p] = it; mine[key[1]] = x.but(st="gone")
                    if C[4] != "gone": ups.append((p, mine[key[1]].out(), it[0]))
                    continue
                if x and C and (L[4] == C[4] == "sup" or first and LIVE not in (L[4], C[4])): take(); continue
                said = s.answer.pop(p, None)
                if said:                                       # the user's own choice, true everywhere
                    kept, other = (L, C) if said == "here" else (C, L)
                    if other and other[4] == LIVE and not (kept and kept[4] == LIVE): w.retired.add(other[2]); w.acted.add((c == "G", i))
                    if kept and kept[4] == LIVE:
                        w.retired.discard(kept[2])
                    elif x: s.taken_back(x)
                    if kept and kept[4] == LIVE:
                        for q in w.pc: q.dead = {z: v for z, v in q.dead.items() if swap(*z) != i}
                    if said == "cloud": s.dead.pop(key, None); take()
                    else:
                        base[p] = it
                        ups.append((p, L, it[0])); w.keptt.discard(L and L[2])
                    continue
                conf[p] = it
        for p in drop:
            v = cl.it.get(p)
            if v and v[1]: ups = [u for u in ups if u[0] != p]; ups.append((p, LEFT, v[0])); base.pop(p, None); conf.pop(p, None); wait.pop(p, None)
        # ---- the last checks on everything that goes
        if s.page: ups.append((("page", s.page), "ledger", 0)); s.page = None
        if "no-final-filter" not in BUG: ups = [u for u in ups if u[0][0] != "page"]
        while "no-gate" not in BUG and s.stage >= 0:
            going = {u[0] for u in ups if u[1]}
            def passes(p, b):
                if p[0] != "c" or not b or b[4] not in ("sup", "dep") or not b[5]: return True
                if b[4] == "dep": return "no-moved-check" in BUG
                home = {swap(groups[p[1]], x.id): x for x in facts[groups[p[1]]].values()}; i, seen = b[5], set()
                if "gone-replacement-passes" in BUG and i not in home: return True
                while i and i not in seen:
                    seen.add(i)
                    if ("c", p[1], i) in going or base.get(("c", p[1], i), (0, LEFT))[1] != LEFT: return True
                    if "chain-one-step" in BUG: return False
                    x = home.get(i)
                    if x: i = x.out()[5] if x.st == "sup" else None
                    else: i = next((k for k, z in sorted(home.items()) if i in z.out()[3]), None)
                return False
            stay = [u for u in ups if passes(*u[:2])]
            if len(stay) == len(ups): break
            ups = stay
        step(); s.facts = facts; step()                             # one transaction
        s.base, s.conf, s.wait = base, conf, wait; s.last = max([s.last] + [v[0] for v in pulled.values()])
        asleep = {z for z in s.held if z[0] != "G" and not (share and z[0] in s.num)}
        if "skip-drops-held" in BUG: asleep = set()
        s.held = held | asleep | ({(c, x.id) for c, d in facts.items() for x in d.values() if x.keep} if s.stage > 0 else set())
        if s.merge and any(z[0] == "G" for z in held): s.open = True
        s.groups = {n: (c, n in groups and ready[n]) for n, c in [("G", "G")] + [(n, c) for c, n in s.num.items() if n]}; s.fresh = s.merge = False; step()
        ups.sort(key=lambda u: (u[0][0] == "c", "old-order" not in BUG and bool(u[0][0] == "c" and u[1] and u[1][4] in ("sup", "dep")), u[0]))
        for p, b, v in ups:
            if p[0] == "c" and p[1] != "G" and b:                   # noted before it goes, so a run that ends here forgets nothing
                was = (rows[p[1]].get(p[2]) or (0, None))[1]
                if was and was[4] == LIVE and b[4] != LIVE: s.marked.add((groups[p[1]], swap(groups[p[1]], p[2])))
            got = cl.push(p, b, v, s); step()
            if got is None: again = True; s.last = 0; continue
            if p[0] == "c":
                if b == LEFT: s.picked.pop((groups[p[1]], swap(groups[p[1]], p[2])), None)
                s.base[p] = (got, b)
            step()
        return again

    def inner(s, path): return "I-" + path


class Run:
    OPS = dict(write=14, restate=5, forget=4, keep=3, sync=24, crash=6, switch=.6, losestate=1.2, losenum=.6, bak=2, restore=1.5, restoreK=.8,
               copy=.4, link=14, unlink=1, undo=2, tidy=5, erase=1.5, settle=3, conf=3, heldans=3, up=3, badnum=.6, reinstall=.6, rehome=1, promote=.8, consent=.8,
               unread=.6, page=.6, unmark=.6, expire=1.2, empty=.6)

    def __init__(s, seed, stage=3, steps=70):
        s.r = r = random.Random(seed); s.w = World(2 + seed % 2); s.stage, s.steps, s.log, s.linked = stage, steps, [], 0
        s.key = {}; s.wrong = seed % 3 == 0; s.undone = s.erased = 0; s.tries = collections.Counter()
        for p in s.w.pc:
            place = r.choice(["", "u%d/" % p.i])                    # the same path on both computers, or not
            for path in "ab"[:r.choice([1, 2])]: p.folders[place + path] = r.choice(["R0", "R1"])
            p.stage = r.randint(-1, stage) if seed % 4 == 1 else stage
            p.root = {p.inner(x): v if r.random() < .3 else None for x, v in p.folders.items()}
            p.consent = "yes" if seed % 4 == 0 else r.choice([None, "yes", "yes", "yes", "no"])

    def of(s, p, c): return None if c == "G" else p.repo(c)
    def mixed(s, p, c):
        n = p.num.get(c); return n and len({s.of(q, d) for q in s.w.pc if q.cloud == p.cloud for d, m in q.num.items() if m == n}) > 1

    def limit(s, p):
        """Without its file a computer cannot tell any more what it stated or ended: a limit the design states openly."""
        s.w.unsure |= {t for i, c, t in s.w.told if i == p.i} | {x.t for c, i in p.said | p.ended for x in [p.facts.get(c, {}).get(i) or p.apart[c].get(i)] if x} | {x.t for c, d in p.facts.items() if c != "G" for x in d.values()}

    def alone(s, t): return sum(x.t == t for q in s.w.pc for d in q.facts.values() for x in d.values()) == 1 and not any(b and b[2] == t for cl in s.w.clouds for p, (_, b) in cl.it.items() if p[0] == "c")

    def fit(s, p, c):
        """The name a user gives a folder that is another project."""
        n = p.call(c).split("-")[0] + "-" + s.of(p, c)
        while n == p.call(c) or s.taken(n, s.of(p, c)): n += "2"
        return n

    def taken(s, n, repo): return any(b and repo not in s.w.repo[b[2]] for cl in s.w.clouds for _, b in cl.rows()["N:" + n].values())
    def strangers(s, p, c): return any(s.w.repo[x.t].isdisjoint({s.of(p, c)}) for x in p.facts.get(c, {}).values()) and s.tries[p.i, c] < 3

    def answer(s, p, c, wrong=False):
        """The repository is clearly another one: the user answers before anything is shared."""
        cl = s.w.clouds[p.cloud]
        if c not in p.reg or p.num.get(c) or c in p.leaving or p.connect(c, cl): return False
        n = "N:" + p.call(c)
        if any(v == n for d, v in p.num.items() if d != c):
            if p.call(c) != s.fit(p, c): p.rename(c, s.fit(p, c)); return True
            return False
        there = {s.of(q, d) for q in s.w.pc for d, m in q.num.items() if m == n}
        if there <= {s.of(p, c)} or wrong and s.wrong: p.same.add(c)
        else: p.rename(c, s.fit(p, c))
        return True

    def forgot_erase(s, p):
        """A deletion no cloud heard of is lost with the numbers file: a limit the design states openly."""
        s.w.erased -= {i for i in p.ers if not any(i in q.ers for q in s.w.pc if q is not p) and not any(q[2] == i and v[1] is None for q, v in s.w.clouds[0].it.items() if q[0] == "c")}
        for q in s.w.pc: q.dead = {z: v for z, v in q.dead.items() if swap(*z) not in p.ers}

    def mark(s, p, x): p.facts[x.c][x.id] = x.but(keep=True); s.w.keptt.add(x.t); p.allow.discard((x.c, x.id))

    def lost_state(s, p, held):
        for c, i in held:
            x = p.facts.get(c, {}).get(i)
            if x and not x.keep and "held-lost-on-disconnect" not in BUG: s.w.keptt.discard(x.t)

    def step(s):
        r, w = s.r, s.w; p = r.choice(w.pc); w.clock += 1; op = r.choices(list(s.OPS), list(s.OPS.values()))[0]
        c = r.choice([p.inner(x) for x in sorted(p.folders)] + ["G"]); k = r.choice("xy"); s.log.append((op, p.i, c, k))
        # Linking and separating start with a sync, and stop when it cannot run.
        can = c in p.reg and c not in p.unread and p.stage == 3 and not p.numbad and p.consent == "yes"
        own = p.facts.get(c, {}); pick = lambda v: r.choice(sorted(v, key=lambda x: (x.c, x.id)))
        if op == "write":
            t = "same." + k if c != "G" and p.stage > 0 and r.random() < .25 else w.newtok()       # both projects can state the same thing
            if t in w.expired: t = w.newtok()
            w.repo[t] = {"R0", "R1"} if t[0] == "s" else {s.of(p, c)}; s.key[t] = k
            if t[0] == "s": w.public.add(t)
            s.act(p, c, k, t)
        elif op == "restate":
            old = [t for t, rp in w.repo.items() if s.key[t] == k and rp == {s.of(p, c)} and t not in w.keptt | w.expired | w.erasedt]
            if old: t = r.choice(old); w.public.add(t); s.act(p, c, k, t)
        elif op == "forget":
            p.forget(c, k)
            if k in {kk for kk, _ in p.shown(c)}: raise Bad("forgotten fact still shown")
        elif op == "keep" and own and p.stage > 0:
            x = pick(own.values())
            if x.live() and not x.keep and x.t not in w.public and s.alone(x.t): s.mark(p, x)
        elif op == "unmark" and p.stage > 0:
            v = [x for d in p.facts.values() for x in d.values() if x.keep]
            if v:
                t = pick(v).t; w.keptt.discard(t)
                for x in v:
                    if x.t == t: p.facts[x.c][x.id] = x.but(keep=False); p.allow.add((x.c, x.id)); p.held.discard((x.c, x.id))
        elif op == "sync": p.sync()
        elif op == "crash":
            try: p.sync(r.randint(1, 14))
            except Crash: pass
        elif op == "switch":
            w.told = {z: v for z, v in w.told.items() if z[0] != p.i or (v, z[2]) in p.shown(z[1])}         # damage nobody repaired before
            p.dead = {z: v for z, v in p.dead.items() if z[1] in p.facts.get(z[0], {})}
            held = p.migrate(); p.cloud ^= 1; p.new_state(); p.open = p.merge = False
            if p.stage > 0 and "held-lost-on-disconnect" not in BUG: p.held = held
            else: s.lost_state(p, held)
        elif op == "losestate":
            held = p.migrate(); p.new_state(); p.open = p.merge = False; s.lost_state(p, held)
        elif op == "losenum":
            s.limit(p); s.forgot_erase(p); p.num = {}; w.told = {z: v for z, v in w.told.items() if z[0] != p.i or (v, z[2]) in p.shown(z[1])}
            p.dead = {z: v for z, v in p.dead.items() if z[1] in p.facts.get(z[0], {})}; p.name = {}; p.same = set(); p.leaving = {}; p.marked = set(); p.picked = {}; p.ers = set(); p.said = set(); p.ended = set(); p.apart.clear()
        elif op == "bak": p.bk = (set(p.reg), {c: dict(d) for c, d in p.facts.items()})
        elif op == "restore" and p.bk: p.reg = set(p.bk[0])
        elif op == "restoreK" and p.bk:
            for cc, d in p.bk[1].items():
                p.facts.setdefault(cc, {}).update(d)
                for x in d.values():
                    if x.live(): w.retired.discard(x.t); [q.dead.pop((cc2, i), None) for q in w.pc for cc2, i in list(q.dead) if swap(cc2, i) == swap(cc, x.id)]
                    if x.t in w.keptt and not x.keep and (cc, x.id) not in p.held: w.keptt.discard(x.t)
            p.base = {}; p.conf = {}; p.wait = {}; p.tomb = {}; p.last = 0; p.fresh = True
        elif op == "copy" and len(w.pc) < 4:
            q = copy.deepcopy(p, {id(w): w}); q.i = len(w.pc); w.pc.append(q); w.told |= {(q.i, *z[1:]): v for z, v in w.told.items() if z[0] == p.i}
        elif op == "link" and can:
            s.answer(p, c, r.random() < .1)
            if p.num.get(c) and r.random() < .2:                    # give the folder the name of another one
                q = r.choice(w.pc); d = r.choice(sorted(q.name) or [c])
                if d in q.name and s.of(q, d) == s.of(p, c):
                    p.sync()
                    if s.mixed(p, c): [s.limit(z) for z in w.pc if z.num.get(c) == p.num.get(c) or z is p]         # "take everything along" out of a wrong link
                    p.rename(c, q.name[d]); s.linked += 1
        elif op == "undo" and can and p.num.get(c):
            if s.mixed(p, c) or r.random() < .1: p.sync(); p.rename(c, s.fit(p, c), True); s.undone += 1        # now and then by mistake
        elif op == "tidy" and c != "G": p.tidy(c)
        elif op == "erase" and c != "G" and p.stage == 3 and not p.numbad and p.num.get(c) and own and p.cloud == 0:
            v = [x for x in own.values() if not x.keep and x.t[0] == "t" and (c, x.id) not in p.held]
            if v:
                x = pick(v); p.erase(x); s.erased += 1; w.erasedt.add(x.t)
        elif op == "settle":
            for cc in ("G", c):
                by = collections.defaultdict(list)
                for x in p.facts.get(cc, {}).values():
                    if x.live(): by[x.k].append(x)
                v = next((sorted(v, key=lambda x: x.id)[:2] for _, v in sorted(by.items()) if len({x.t for x in v}) > 1), None)
                if v and v[0].t != v[1].t: win = r.choice(v); p.settle(v[0].k, v, win); p.stage > 0 or w.keptt.discard(win.t); break
        elif op == "conf":
            for q in p.conf: p.answer[q] = r.choice(["here", "cloud"])
        elif op == "heldans" and p.held:
            if r.random() < .5: p.send_all()
            else:
                for cc, i in sorted(p.held):
                    x = p.facts.get(cc, {}).get(i)
                    if x and p.stage <= 0: w.answered.add(x.t)          # the old answer is about the whole list
                    if x and x.live() and x.t not in w.public and s.alone(x.t) and (p.stage > 0 or cc == "G"):
                        if p.stage > 0: s.mark(p, x)
                        else: w.keptt.add(x.t)
                p.open = False if p.stage <= 0 else p.open
        elif op == "up" and p.stage < s.stage: p.stage += 1
        elif op == "badnum": p.numbad ^= True
        elif op == "reinstall":
            s.limit(p); q = PC(w, p.i); q.folders = p.folders; q.stage = p.stage; q.root = p.root; q.consent = None; w.pc[w.pc.index(p)] = q; s.forgot_erase(p)
            w.told = {z: v for z, v in w.told.items() if z[0] != p.i}
        elif op == "rehome":
            v = [x for x in p.current("G") if not x.keep and ("G", x.id) not in p.held and x.t not in w.keptt and not x.k.startswith("promoted")]
            if v and c != "G":
                x = pick(v); n = Fact(c, "moved." + x.t, x.t); p.facts.setdefault(c, {}).setdefault(n.id, n); p.reg.add(c); p.said.add((c, n.id)); p.ers.discard(swap(c, n.id)); w.erased.discard(swap(c, n.id))
                p.facts["G"][x.id] = x.but(st="dep", rep=n.id); w.acted.add((True, x.id)); p.did.add(("G", x.id)); w.repo[x.t].add(s.of(p, c)); w.public.add(x.t)
        elif op == "promote" and c != "G" and own:
            x = pick(own.values())
            if x.live() and (c, x.id) not in p.held and (x.keep or x.t not in w.keptt): p.promote(x)
        elif op == "consent": p.consent = r.choice(["yes", "yes", "no"])
        elif op == "unread": p.unread ^= {c} - {"G"}
        elif op == "page" and c != "G": p.page = c
        elif op == "empty" and c != "G" and c in p.facts:
            n = p.top(c); every = all(p.base.get(("c", n, swap(c, x.id)), (0, 0))[1] == x.out() for x in p.facts[c].values())
            if every and p.consent == "yes" and p.cloud == 0:             # damage, while everything is in the cloud too
                if s.mixed(p, c): w.unsure |= {x.t for x in p.facts[c].values()}         # and the others may take it out before it is repaired
                p.facts[c] = {}
        elif op == "expire" and p.current(c):
            x = pick(p.current(c)); w.expired.add(x.t); w.retired.add(x.t)
            for cc in p.facts: p.facts[cc] = {i: z for i, z in p.facts[cc].items() if z.t != x.t or not z.live()}
        s.check()

    def act(s, p, c, k, t):
        p.write(c, k, t)
        if (k, t) not in p.shown(c): raise Bad("stated fact not shown")
        if c != "G": s.w.told[p.i, c, t] = k

    def check(s):
        w = s.w
        for ci, cl in enumerate(w.clouds):
            for p, (_, b) in cl.it.items():
                if p[0] == "c" and b and b[2] in w.keptt: s.why=(p,b); raise Bad("kept fact in the cloud")
        for p in w.pc:
            for c, d in p.facts.items():
                for x in d.values():
                    if x.c != c: raise Bad("fact written for another collection")
                    if x.live() and (c, x.id) in p.dead and not (c != "G" and (x.t in w.unsure or s.of(p, c) not in w.repo[x.t] or s.mixed(p, c))) and x.t in w.retired and w.lifted.get((c == "G", swap(c, x.id)), -1) <= p.dead[c, x.id]: s.why=(p.i,c,x.id,x.t); raise Bad("old answer came back")
                    if c != "G" and x.t in w.repo and w.repo[x.t].isdisjoint({s.of(p, c)}) and s.stage < 3: raise Bad("fact of another project")
            now = {(c, x.id): x.t for c, d in p.facts.items() for x in d.values() if x.live()}
            for (c, i), t in getattr(p, "had", {}).items():
                y = p.facts.get(c, {}).get(i)
                if y and y.st in ("sup", "dep") and (c, i) not in p.did and p.stage >= 0 and not p.old:             # another computer replaced it
                    n = "G" if c == "G" else p.num.get(c); sent = {k: v for k, v in w.ever.items() if k[0] == p.cloud and (k[1] == "G") == (n == "G")}
                    here = any(z.k == y.k and z.st in (LIVE, "gone") for z in p.facts[c].values())
                    if y.rep and swap(c, y.rep) in w.erased: continue
                    if not here and not any(q[2] == y.out()[5] for q in sent) and not any(v[0] == y.k and v[1] in w.expired for v in sent.values()):
                        s.why = (p.i, c, i, t); raise Bad("replaced by nothing")
                if (c, i) in now or t in w.expired or (c == "G", swap(c, i)) in w.acted or any(z[0] == c and u == t for z, u in now.items()): continue
                x = p.facts.get(c, {}).get(i)
                if c != "G" and (w.repo[t].isdisjoint({s.of(p, c)}) or i in p.apart[c]): continue      # taken out when a link was undone
                seen = set()
                while x and x.rep and x.id not in seen and (c == "G", swap(c, x.id)) not in w.acted: seen.add(x.id); last = x.rep; x = p.facts[c].get(x.rep)
                if x and (c == "G", swap(c, x.id)) in w.acted or not x and seen and swap(c, last) in w.erased: continue
                if s.log[-1][0] != "empty": s.why=(p.i,c,i,t); raise Bad("current fact lost")
            p.had = now; p.old = p.stage < 0                       # what test.39 took before its update is not undone

    def finish(s):
        w = s.w; r = s.r
        for p in w.pc:
            if p.cloud:
                held = p.migrate(); p.cloud = 0; p.new_state(); p.open = p.merge = False; s.lost_state(p, held); p.held = held if p.stage > 0 else set()
            p.stage = s.stage; p.numbad = False; p.consent = "yes"; p.unread = set(); p.page = None
            p.reg |= {p.inner(x) for x in p.folders if p.inner(x) in p.facts}
        def all_sync(k):
            for _ in range(k):
                for p in w.pc:
                    for q in p.conf: p.answer[q] = r.choice(["here", "cloud"])
                    p.sync(); p.send_all(); s.check()
        all_sync(2)
        for _ in range(20):                                       # one computer notices each wrong link and says so
            if s.stage < 3: break
            n = sum([s.answer(p, c) for p in w.pc for c in sorted(p.inner(x) for x in p.folders)])
            v = [(p, c) for p in w.pc for c in sorted(p.num) if s.mixed(p, c) or s.strangers(p, c)]
            if v: p, c = r.choice(v); s.tries[p.i, c] += 1; p.sync(); p.rename(c, s.fit(p, c), True); s.undone += 1
            elif not n: break
            all_sync(2)
        else: raise Bad("a wrong link does not end")
        all_sync(4)
        before = [c.v for c in w.clouds]
        for p in w.pc + w.pc: p.sync()
        if before != [c.v for c in w.clouds]: raise Bad("does not settle")
        groups = collections.defaultdict(list)
        for p in w.pc:
            groups["G"].append((p, "G"))
            if s.stage == 3:
                for c in p.num: groups[p.top(c)].append((p, c))
        cl = w.clouds[0]
        for n, v in groups.items():
            sent = {(b[1], b[2]) for q, (_, b) in cl.it.items() if q[0] == "c" and q[1] == n and b and b[4] == LIVE and b[2] not in w.expired}
            for p, c in v:
                see = sorted((x.k, x.t) for x in p.current(c) if not x.keep)
                late = {(p.facts[c][swap(c, q[2])].k, p.facts[c][swap(c, q[2])].t) for q in p.wait if q[1] == n and swap(c, q[2]) in p.facts[c]}
                d = p.facts[c]
                def waits(x):                                     # its last replacement never goes up
                    seen = set()
                    while x and x.id not in seen:
                        if x.keep or x.st == "dep": return True
                        if x.st in (LIVE, "gone"): return False
                        seen.add(x.id); x = d.get(x.rep) if x.rep else None
                        if x is None: return True
                    return False
                if set(see) - sent - late or sent - set(see) - {(x.k, x.t) for x in d.values() if x.keep or (x.st in ("dep", "sup") and waits(x))}: s.why=(n,p.i,c,see,sent); raise Bad("screens differ")
        if s.stage < 3: return
        for n, v in w.clouds[0].rows().items():                            # deleted for good is gone everywhere
            for i, (_, b) in v.items():
                if n != "G" and i in w.erased and b: s.why = (n, i, b); raise Bad("a deleted fact is still in the cloud")
        for p in w.pc:
            for c in p.num:
                for x in [*p.facts.get(c, {}).values(), *p.apart[c].values()]:
                    if swap(c, x.id) in w.erased and not x.keep: s.why = (p.i, c, x.id, x.t); raise Bad("a deleted fact is still on a computer")
                for x in p.facts.get(c, {}).values():
                    if w.repo[x.t].isdisjoint({s.of(p, c)}) and x.t not in w.unsure: s.why = (p.i, c, x.t); raise Bad("another project after the undo")
        if True:
            for (i, c, t), k in sorted(w.told.items()):           # what a user stated in a folder and nobody of that project took back
                p = next(p for p in w.pc if p.i == i)
                if t in w.expired | w.erasedt | w.unsure or (s.of(p, c), t) in w.ownret: continue
                d = p.facts.get(c, {})
                if (k, t) not in p.shown(c) and any(x.t == t and x.rep and (swap(c, x.rep) in w.erased or x.rep not in d) for x in d.values()): continue        # its answer was deleted for good, or its date passed
                if (k, t) not in p.shown(c) and any(x.t == t and p.ends_at(x, d, lambda q: (c, q) in p.said) for x in d.values()): continue
                if (k, t) not in p.shown(c): s.why = (i, c, k, t); raise Bad("own fact lost")


def one(seed, **kw):
    r = Run(seed, **kw)
    try:
        for _ in range(r.steps): r.step()
        r.finish(); return None, r
    except Bad as e: return str(e), r


if __name__ == "__main__":
    first, last = int(sys.argv[1]), int(sys.argv[2]); rest = sys.argv[3:]
    stage = int(rest.pop(0)) if rest and rest[0].isdigit() else 3
    BUG |= set(rest); found = collections.Counter(); seeds = {}; n = collections.Counter(); end = time.time() + 60 if rest else float("inf")
    for seed in range(first, last):
        if time.time() > end: break
        e, r = one(seed, stage=stage); n["orders"] += 1; n["with a link"] += r.linked > 0; n["undone"] += r.undone > 0; n["erased"] += r.erased > 0; n["past a stated limit"] += bool(r.undone and r.w.unsure)
        if e: found[e] += 1; seeds.setdefault(e, seed)
    print("stage", stage, rest, first, "violations", sum(found.values()), dict(found), seeds, dict(n), flush=True)
