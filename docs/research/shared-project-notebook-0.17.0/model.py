"""Model of "one shared notebook per project" (ADR-0038). Not product code: it only shows
whether the rules hold when computers do things in any order.

Usage: model.py FIRST LAST [STAGE] [DEFECT ...]
STAGE is the last merged PR on every computer: 0-3, default 3. Some computers start older; -1 is
test.39, which sends every mark unchecked. A run that needs too much work, or still sends when
nothing changed, is reported as "does not settle".
"""
import collections, copy, hashlib, random, sys

import table

TABLE = table.load()                # what to do with one project fact
BUG = set()
LIVE = "on"                       # other states: "sup" replaced, "dep" moved, "gone" forgotten


def digest(*a): return hashlib.sha256(repr(a).encode()).hexdigest()[:12]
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
            old = s.it[p][1]
            if p[1] != "G" or old and old[2] not in w.expired: raise Bad("deletion sent for a fact nobody deleted")
        if p[0] == "c" and b and b[4] in ("sup", "dep") and b[5] and q.stage >= 0:
            same = [v for z, (_, v) in s.it.items() if z[:2] == p[:2] and z != p and (z[2] == b[5] or v and v[1] == b[1] and v[4] in (LIVE, "gone"))]
            home = {x.out()[0]: x.out() for x in q.facts[next((c for c, n in q.num.items() if n == p[1]), "G")].values()}; i, seen = b[5], set()
            while i and i not in seen and not same: seen.add(i); same = ("c", p[1], i) in s.it; i = home[i][5] if i in home else None
            if b[4] == "dep" or not same: raise Bad("a mark sent before its replacement")
        s.v += 1; s.it[p] = (s.v, b)
        if p[0] == "c" and b: w.ever[w.clouds.index(s), p[1], p[2]] = b[1:3]
        return s.v


class World:
    def __init__(s, n):
        s.clouds = [Cloud(s), Cloud(s)]; s.tok = s.rand = 0
        s.keptt = set(); s.expired = set(); s.ever = {}; s.public = set(); s.retired = set(); s.answered = set(); s.acted = set()
        s.mixed = False; s.said = []; s.clock = s.work = 0; s.lifted = {}
        s.pc = [PC(s, i) for i in range(n)]

    def newtok(s): s.tok += 1; return "t%d" % s.tok


class PC:
    def __init__(s, w, i):
        s.w, s.i, s.stage, s.consent = w, i, 3, "yes"
        s.facts = {"G": {}}; s.reg = {"G"}; s.folders = {}
        s.num = {}; s.left = {}; s.other = collections.defaultdict(set); s.numbad = False
        s.cloud = 0; s.held = set(); s.open = s.merge = s.heldfile = False; s.allow = set()
        s.unread = set(); s.page = None; s.bk = None; s.synced = 0; s.dead = {}; s.did = set(); s.old = False; s.conf = {}; s.answer = {}
        s.new_state()

    def new_state(s): s.last = 0; s.base = {}; s.held = set(); s.fresh = True; s.conf = {}; s.wait = {}; s.answer = {}; s.groups = {}

    # ---- what the user sees and does here
    def current(s, c): return [x for x in s.facts.get(c, {}).values() if x.live() and x.t not in s.w.expired]
    def shown(s, c): return {(x.k, x.t) for x in s.current(c)}

    def public(s, x):
        n = "G" if x.c == "G" else s.num.get(x.c)
        b = n and s.base.get(("c", n, swap(x.c, x.id)))
        return bool(b and b[1])

    def inherits(s, targets, t):
        if s.stage < 1 or "no-inherit-keep" in BUG: return False
        plain = [x for x in targets if not x.keep and ("unmarked-is-public" in BUG or s.public(x))]
        return any(x.keep for x in targets) and not any(x.t == t for x in plain)

    def retire(s, x, st, rep=None):
        s.facts[x.c][x.id] = x.but(st=st, rep=rep); s.w.retired.add(x.t); s.dead[x.c, x.id] = s.synced; s.did.add((x.c, x.id)); s.w.acted.add((x.c == "G", swap(x.c, x.id)))

    def write(s, c, k, t):
        s.reg.add(c); d = s.facts.setdefault(c, {})
        same = [x for x in d.values() if x.k == k and x.live()]
        if any(x.t == t for x in same) and all(x.t == t for x in same): return
        back = next((x for x in d.values() if x.k == k and x.t == t and x.st == "gone"), None)
        if back and not same:
            d[back.id] = back.but(st=LIVE); s.w.retired.discard(t)
            s.w.lifted[c == "G", swap(c, back.id)] = s.w.clock
            for q in s.w.pc: q.dead = {z: v for z, v in q.dead.items() if swap(*z) != swap(c, back.id)}
            return
        n = Fact(c, k, t, [x.id for x in same], s.inherits(same, t))
        while n.id in d: n = Fact(c, k, t, n.sup + (n.id,), n.keep)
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
        for x in v: s.retire(x, "sup", n.id)
        s.facts[win.c][n.id] = n; s.w.retired.discard(win.t); return n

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

    # ---- links (P3)
    def link(s, c, n):
        """The user said that the shared notebook `n` is the project of the folder `c`."""
        if s.num.get(c) == n: return
        if s.num.get(c): s.left[c] = (s.num[c], n)
        s.num[c] = n; s.other[c].discard(n)

    def unlink(s, c):
        """A new notebook for this folder. Every fact stays on both sides."""
        if c not in s.num: return
        old = s.num[c]
        if "unlink-keeps-state" in BUG: moved = {("c", "N%d" % s.w.rand, p[2]): b for p, b in s.base.items() if p[1] == old}
        s.other[c].add(old); s.left.pop(c, None)
        s.num[c] = s.fresh_number()
        if "unlink-keeps-state" in BUG: s.base.update(moved); s.groups[s.num[c]] = (c, True)

    def fresh_number(s): s.w.rand += 1; return "N%d" % (s.w.rand - 1)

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
        """Whether the fact that replaces `b` is here or in the cloud, over any number of steps."""
        if b[4] not in ("sup", "dep") or not b[5] or "marks-taken-blindly" in BUG: return True
        i, seen = b[5], set()
        while i and i not in seen and b[4] != "dep":
            seen.add(i)
            if ("c", p[1], i) in pulled or ("c", p[1], i) in base or any(swap(x.c, x.id) == i for x in mine.values()): return True
            i = next((v[1][0] for q, v in sorted(pulled.items()) if q[0] == "c" and q[1] == p[1] and v[1] and i in v[1][3]), None)
        return False

    def follow(s, n, intro):
        """Where the notebook `n` was moved to. A ring of moves ends at its smallest number."""
        seen = [n]
        while (m := intro.get(seen[-1], {}).get("joined")) and "joined-ignored" not in BUG:
            if m in seen: return min(seen[seen.index(m):]) if "ring-not-solved" not in BUG else m
            seen.append(m)
        return seen[-1]

    def round(s, step):
        w, cl = s.w, s.w.clouds[s.cloud]; again = False
        w.work += 1
        if w.work > 2000: raise Bad("does not settle")
        if s.stage < 0 and any(p[0] == "intro" for p in cl.it): return False       # an unknown path stops test.39
        s.migrate()
        share = s.stage >= 3 and not s.numbad and (s.consent == "yes" or "no-first-question" in BUG)
        if s.stage >= 2 and not s.numbad:
            new = [c for c in sorted(s.inner(p) for p in s.folders) if share and c in s.reg and c not in s.num]
            if new:
                for c in new: s.num[c] = s.fresh_number()
                step()
        intro = {p[1]: v[1] for p, v in cl.it.items() if p[0] == "intro"}      # saved with the state
        groups = {"G": "G"} | ({n: c for c, n in s.num.items()} if share else {})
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
        hold = s.fresh and cl.v > 0 and "no-hold-after-loss" not in BUG
        if s.fresh and cl.v > 0: s.merge = True; step()
        base, conf, wait = dict(s.base), dict(s.conf), dict(s.wait)
        facts = {c: dict(d) for c, d in s.facts.items()}
        ups, held = [], set()
        for n, c in sorted(groups.items()):
            mine = facts.setdefault(c, {}) if c in s.reg or c == "G" else {}
            here = {swap(c, x.id): x for x in mine.values()}
            for i in sorted(set(here) | {p[2] for p in set(base) | set(pulled) | set(conf) | set(wait) if p[0] == "c" and p[1] == n}):
                p = ("c", n, i); x = here.get(i); key = (c, x.id if x else swap(c, i))
                if c != "G":
                    b = base.get(p, (0, None)); it = pulled.get(p) or conf.get(p) or wait.get(p) or b
                    cloud = "content" if it[1] else "deleted" if it[0] and p in pulled else "none"
                    mark = "none"
                    if x and x.keep and "send-kept" not in BUG: mark = "kept"
                    elif x and key not in s.allow and (hold or key in s.held): mark = "held"
                    act = TABLE["present" if ready[n] and x else "absent" if ready[n] else "unreadable", bool(b[1]), cloud, mark]
                    if act == "skip":
                        if key in s.held: held.add(key)
                        continue
                    if act == "nothing": continue
                    if act == "hold": held.add(key); continue
                    if act == "send": ups.append((p, x.out(), it[0])); continue
                    if act == "receive-again" and "missing-means-deleted" not in BUG: raise AssertionError("its base is gone already")
                    if act == "receive" and it[1][2] in w.expired: base[p] = (it[0], None); continue     # its date has passed
                elif x and x.keep and "send-kept" not in BUG:      # nothing may be concluded
                    if key in s.held: held.add(key)
                    continue
                b = base.get(p, (0, None)); it = pulled.get(p) or conf.get(p) or wait.get(p) or b
                L, B, C = x.out() if x else None, b[1], it[1]
                changed = it[0] != b[0]
                def take():
                    if C is None: mine.pop(key[1], None)
                    else: y = inward(c, C); mine[y.id] = y
                    base[p] = (it[0], C)
                conf.pop(p, None); wait.pop(p, None)
                if L == C: base[p] = it; continue
                if x and x.live() and C and not s.arrives(p, C, pulled, base, mine) and s.stage >= 0:
                    wait[p] = it; continue                          # a mark whose replacement did not come
                if L == B: take(); continue
                if not changed:
                    if x and it[0] == 0 and key not in s.allow and (hold or key in s.held): held.add(key)
                    else: ups.append((p, L, it[0]))
                    continue
                if x and C and L[:4] == C[:4] and "gone" in (L[4], C[4]) and LIVE in (L[4], C[4]):
                    # only the "forgotten" label differs, and that one wins
                    base[p] = it; mine[key[1]] = x.but(st="gone")
                    if C[4] != "gone": ups.append((p, mine[key[1]].out(), it[0]))
                    continue
                if x and C and L[4] == C[4] == "sup": take(); continue
                said = s.answer.pop(p, None)
                if said:                                       # the user's own choice, true everywhere
                    kept, other = (L, C) if said == "here" else (C, L)
                    if other and other[4] == LIVE and not (kept and kept[4] == LIVE): w.retired.add(other[2]); w.acted.add((c == "G", i))
                    if kept and kept[4] == LIVE:
                        w.retired.discard(kept[2])
                        for q in w.pc: q.dead = {z: v for z, v in q.dead.items() if swap(*z) != i}
                    if said == "cloud": take()
                    else: base[p] = it; ups.append((p, L, it[0])); w.keptt.discard(L and L[2])
                    continue
                conf[p] = it
            # Not a rule but a defect: letting the smaller number win by itself. An interrupted upload
            # can hide that one is a later version of the other, and then both end up replaced.
            if c != "G" and ready[n] and "twins-joined" in BUG:
                group = collections.defaultdict(list)
                for x in mine.values():
                    q = ("c", n, swap(c, x.id))
                    if x.live() and not x.keep and base.get(q, (0, None))[1]: group[x.k, x.t].append((swap(c, x.id), x))
                for v in group.values():
                    v.sort(key=lambda z: z[0])
                    for i, x in v[1:]:
                        y = mine[x.id] = x.but(st="sup", rep=v[0][1].id); q = ("c", n, i)
                        ups = [u for u in ups if u[0] != q]; ups.append((q, y.out(), base.get(q, (0,))[0]))
            if c != "G" and ready[n]:
                now = {"joined": None}
                if ("intro", n) not in cl.it: ups.append((("intro", n), now, 0))
        if share:
            for c, (old, to) in sorted(s.left.items()):
                v = cl.it.get(("intro", old))
                if v and v[1]["joined"] and "moves-fight" not in BUG: del s.left[c]       # said once, the first one counts
                elif v and v[1]["joined"] != to: ups.append((("intro", old), {"joined": to}, v[0]))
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
                    if ("c", p[1], i) in going or ("c", p[1], i) in base: return True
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
        s.groups = {n: (c, n in groups and ready[n]) for n, c in [("G", "G")] + [(n, c) for c, n in s.num.items()]}; s.fresh = s.merge = False; step()
        ups.sort(key=lambda u: (u[0][0] == "c", "old-order" not in BUG and bool(u[0][0] == "c" and u[1] and u[1][4] in ("sup", "dep")), u[0]))
        for p, b, v in ups:
            got = cl.push(p, b, v, s); step()
            if got is None: again = True; s.last = 0; continue
            if p[0] == "c": s.base[p] = (got, b)
            step()
        if share:
            for c, n in sorted(s.num.items()):
                to = s.follow(n, intro)
                if to != n and to not in s.other[c] and to not in s.num.values():
                    s.num[c] = to; again = True
                    if s.left.get(c, (None,))[0] == to: del s.left[c]
                    step()
        return again

    def inner(s, path): return "I-" + path


class Run:
    OPS = dict(write=14, restate=5, forget=4, keep=3, sync=24, crash=6, switch=.6, losestate=1.2, losenum=.6, bak=2, restore=1.5, restoreK=.8,
               copy=.4, link=14, unlink=1.2, settle=3, conf=3, heldans=3, up=3, badnum=.6, reinstall=.6, rehome=1, promote=.8, consent=.8,
               unread=.6, page=.6, unmark=.6, expire=1.2, empty=.6)

    def __init__(s, seed, stage=3, steps=70):
        s.r = r = random.Random(seed); s.w = World(2 + seed % 2); s.stage, s.steps, s.log, s.linked = stage, steps, [], 0
        s.repo = {}; s.wrong = seed % 5 == 0; s.simple = True
        for p in s.w.pc:
            for path in "ab"[:r.choice([1, 2])]: p.folders[path] = r.choice(["R0", "R1"])
            p.stage = r.randint(-1, stage) if seed % 4 == 1 else stage
            p.consent = "yes" if seed % 4 == 0 else r.choice([None, "yes", "yes", "yes", "no"])

    def of(s, p, c): return p.folders[c[2:]]
    def alone(s, t): return sum(x.t == t for q in s.w.pc for d in q.facts.values() for x in d.values()) == 1 and not any(b and b[2] == t for cl in s.w.clouds for p, (_, b) in cl.it.items() if p[0] == "c")

    def mark(s, p, x): p.facts[x.c][x.id] = x.but(keep=True); s.w.keptt.add(x.t); p.allow.discard((x.c, x.id))

    def lost_state(s, p, held):
        for c, i in held:
            x = p.facts.get(c, {}).get(i)
            if x and not x.keep and "held-lost-on-disconnect" not in BUG: s.w.keptt.discard(x.t)

    def step(s):
        r, w = s.r, s.w; p = r.choice(w.pc); w.clock += 1; op = r.choices(list(s.OPS), list(s.OPS.values()))[0]
        c = r.choice([p.inner(x) for x in sorted(p.folders)] + ["G"]); k = r.choice("xy"); s.log.append((op, p.i, c, k))
        own = p.facts.get(c, {}); pick = lambda v: r.choice(sorted(v, key=lambda x: (x.c, x.id)))
        if op == "write":
            t = w.newtok(); s.repo[t] = ({None if c == "G" else s.of(p, c)}, k); s.act(p, c, k, t)
        elif op == "restate":
            old = [t for t, (rp, kk) in s.repo.items() if kk == k and rp == {None if c == "G" else s.of(p, c)} and t not in w.keptt | w.expired]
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
            held = p.migrate(); p.cloud ^= 1; p.new_state(); p.open = p.merge = False; s.simple = False
            if p.stage > 0 and "held-lost-on-disconnect" not in BUG: p.held = held
            else: s.lost_state(p, held)
        elif op == "losestate":
            held = p.migrate(); p.new_state(); p.open = p.merge = False; s.lost_state(p, held)
        elif op == "losenum": p.num = {}; p.left = {}; p.other.clear(); s.simple = False
        elif op == "bak": p.bk = (set(p.reg), {c: dict(d) for c, d in p.facts.items()})
        elif op == "restore" and p.bk: p.reg = set(p.bk[0])
        elif op == "restoreK" and p.bk:
            for cc, d in p.bk[1].items():
                p.facts.setdefault(cc, {}).update(d)
                for x in d.values():
                    if x.live(): w.retired.discard(x.t); [q.dead.pop((cc2, i), None) for q in w.pc for cc2, i in list(q.dead) if swap(cc2, i) == swap(cc, x.id)]
                    if x.t in w.keptt and not x.keep and (cc, x.id) not in p.held: w.keptt.discard(x.t)
            p.base = {}; p.conf = {}; p.wait = {}; p.last = 0; p.fresh = True
        elif op == "copy" and len(w.pc) < 4:
            q = copy.deepcopy(p, {id(w): w}); q.i = len(w.pc); w.pc.append(q)
        elif op == "link" and c != "G" and p.stage == 3 and not p.numbad and c in p.num:
            cl = w.clouds[p.cloud]; seen = {q[1] for q, v in cl.it.items() if q[0] == "intro" and not v[1]["joined"]}
            cand = sorted(n for n in seen if n not in p.num.values() and n not in p.other[c])
            if cand:
                n = r.choice(cand); rps = {y for q, (_, b) in cl.it.items() if q[0] == "c" and q[1] == n and b and None not in s.repo[b[2]][0] for y in s.repo[b[2]][0]}
                if len(rps) == 1:
                    truth = rps == {s.of(p, c)}
                    if truth or s.wrong:
                        w.mixed |= not truth; p.sync(); s.linked += 1          # first settle with the present number
                        if n not in p.num.values(): w.said.append((p.num[c], n)); p.link(c, n)
        elif op == "unlink" and c != "G" and p.stage == 3 and not p.numbad and c in p.num:
            if s.wrong or r.random() < .3: before = p.shown(c); p.unlink(c); s.simple = False; assert before == p.shown(c)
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
                    if x and x.live() and s.alone(x.t) and (p.stage > 0 or cc == "G"):
                        if p.stage > 0: s.mark(p, x)
                        else: w.keptt.add(x.t)
                p.open = False if p.stage <= 0 else p.open
        elif op == "up" and p.stage < s.stage: p.stage += 1
        elif op == "badnum": p.numbad ^= True
        elif op == "reinstall":
            q = PC(w, p.i); q.folders = p.folders; q.stage = p.stage; q.consent = None; w.pc[w.pc.index(p)] = q; s.simple = False
        elif op == "rehome":
            v = [x for x in p.current("G") if not x.keep and ("G", x.id) not in p.held and x.t not in w.keptt and not x.k.startswith("promoted")]
            if v and c != "G":
                x = pick(v); n = Fact(c, "moved." + x.t, x.t); p.facts.setdefault(c, {}).setdefault(n.id, n); p.reg.add(c)
                p.facts["G"][x.id] = x.but(st="dep", rep=n.id); w.acted.add((True, x.id)); p.did.add(("G", x.id)); s.repo[x.t][0].add(s.of(p, c)); w.public.add(x.t)
        elif op == "promote" and c != "G" and own:
            x = pick(own.values())
            if x.live() and (c, x.id) not in p.held and (x.keep or x.t not in w.keptt): p.promote(x)
        elif op == "consent": p.consent = r.choice(["yes", "yes", "no"])
        elif op == "unread": p.unread ^= {c} - {"G"}
        elif op == "page" and c != "G": p.page = c
        elif op == "empty" and c != "G" and c in p.facts:
            n = p.num.get(c); every = all(p.base.get(("c", n, swap(c, x.id)), (0, 0))[1] == x.out() for x in p.facts[c].values())
            if every and p.consent == "yes" and p.cloud == 0: p.facts[c] = {}             # damage, while everything is in the cloud too
        elif op == "expire" and p.current(c):
            x = pick(p.current(c)); w.expired.add(x.t); w.retired.add(x.t)
            for cc in p.facts: p.facts[cc] = {i: z for i, z in p.facts[cc].items() if z.t != x.t or not z.live()}
        s.check()

    def act(s, p, c, k, t):
        p.write(c, k, t)
        if (k, t) not in p.shown(c): raise Bad("stated fact not shown")

    def check(s):
        w = s.w
        for ci, cl in enumerate(w.clouds):
            for p, (_, b) in cl.it.items():
                if p[0] == "c" and b and b[2] in w.keptt: s.why=(p,b); raise Bad("kept fact in the cloud")
        for p in w.pc:
            for c, d in p.facts.items():
                for x in d.values():
                    if x.c != c: raise Bad("fact written for another collection")
                    if x.live() and (c, x.id) in p.dead and x.t in w.retired and w.lifted.get((c == "G", swap(c, x.id)), -1) <= p.dead[c, x.id]: s.why=(p.i,c,x.id,x.t); raise Bad("old answer came back")
                    if c != "G" and x.t in s.repo and s.repo[x.t][0].isdisjoint({s.of(p, c)}) and not w.mixed: raise Bad("fact of another project")
            now = {(c, x.id): x.t for c, d in p.facts.items() for x in d.values() if x.live()}
            for (c, i), t in getattr(p, "had", {}).items():
                y = p.facts.get(c, {}).get(i)
                if y and y.st in ("sup", "dep") and (c, i) not in p.did and p.stage >= 0 and not p.old:             # another computer replaced it
                    n = "G" if c == "G" else p.num.get(c); sent = {k: v for k, v in w.ever.items() if k[0] == p.cloud and (k[1] == "G") == (n == "G")}
                    here = any(z.k == y.k and z.st in (LIVE, "gone") for z in p.facts[c].values())
                    if not here and not any(q[2] == y.out()[5] for q in sent) and not any(v[0] == y.k and v[1] in w.expired for v in sent.values()):
                        s.why = (p.i, c, i, t); raise Bad("replaced by nothing")
                if (c, i) in now or t in w.expired or (c == "G", swap(c, i)) in w.acted or any(z[0] == c and u == t for z, u in now.items()): continue
                x = p.facts.get(c, {}).get(i)
                seen = set()
                while x and x.rep and x.id not in seen and (c == "G", swap(c, x.id)) not in w.acted: seen.add(x.id); x = p.facts[c].get(x.rep)
                if x and (c == "G", swap(c, x.id)) in w.acted: continue
                if s.log[-1][0] != "empty": s.why=(p.i,c,i,t); raise Bad("current fact lost")
            p.had = now; p.old = p.stage < 0                       # what test.39 took before its update is not undone

    def finish(s):
        w = s.w
        for p in w.pc:
            if p.cloud: held = p.migrate(); p.cloud = 0; p.new_state(); p.open = p.merge = False; s.lost_state(p, held); p.held = held if p.stage > 0 else set()
            p.stage = s.stage; p.numbad = False; p.consent = "yes"; p.unread = set(); p.page = None
            p.reg |= {p.inner(x) for x in p.folders if p.inner(x) in p.facts}
        for _ in range(8):
            for p in w.pc:
                for q in p.conf: p.answer[q] = s.r.choice(["here", "cloud"])
                p.sync(); p.send_all(); s.check()
        before = [c.v for c in w.clouds]
        for p in w.pc + w.pc: p.sync()
        if before != [c.v for c in w.clouds]: raise Bad("does not settle")
        groups = collections.defaultdict(list)
        for p in w.pc:
            groups["G"].append((p, "G"))
            if s.stage == 3:
                for c, n in p.num.items(): groups[n].append((p, c))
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
        if s.simple and s.stage == 3 and not any(l[0] in ("unlink", "copy") for l in s.log):
            for a, b in w.said:                                   # every "same project" ends in one notebook
                intro = {q[1]: x[1] for q, x in cl.it.items() if q[0] == "intro"}
                if intro.get(a, {}).get("joined") not in (None, b): continue      # that notebook had moved already
                users = lambda n: [1 for p in w.pc if n in p.num.values()]
                if a in intro and b in intro and w.pc[0].follow(a, intro) != w.pc[0].follow(b, intro) and users(a) and users(b): raise Bad("two notebooks after one yes")


def one(seed, **kw):
    r = Run(seed, **kw)
    try:
        for _ in range(r.steps): r.step()
        r.finish(); return None, r
    except Bad as e: return str(e), r


if __name__ == "__main__":
    first, last = int(sys.argv[1]), int(sys.argv[2]); rest = sys.argv[3:]
    stage = int(rest.pop(0)) if rest and rest[0].isdigit() else 3
    BUG |= set(rest); found = collections.Counter(); seeds = {}; linked = 0
    for seed in range(first, last):
        e, r = one(seed, stage=stage); linked += r.linked > 0
        if e: found[e] += 1; seeds.setdefault(e, seed)
    print("stage", stage, rest, first, last, "violations", sum(found.values()), dict(found), seeds, "with a link", linked)
