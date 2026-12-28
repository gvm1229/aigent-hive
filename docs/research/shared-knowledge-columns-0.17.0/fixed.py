"""The orders two reviews found, one by one, with the expected screens. Usage: fixed.py [defect]"""
import random, sys, model as m
m.D = sys.argv[1] if len(sys.argv) > 1 else ''
def start(*who, link=True):
    random.seed(1); w = m.World(); c = m.Cloud(); p = [m.PC(w, t, c) for t in who]
    if link: [x.link() for x in p]
    return [w, c] + p
def on(p): return sorted(m.text(f) for f in p.current())
def go(*p): [x.sync() for _ in range(3) for x in p]
def move(p, new): p.cloud = new; p.sync()                     # the old cloud was not reachable any more
bad = 0
def check(name, got, want):
    global bad
    if got != want: bad += 1; print('FAIL', name, got)
    elif not m.D: print('ok  ', name)
x = 'a/x'
w, c, pc, mac = start('P', 'P'); pc.say(x); go(pc, mac); mac.end(x, 'forgot'); pc.say(x); pc.sync(); go(mac, pc)
check('Mac forgets offline while PC says it again', (on(pc), on(mac)), (['x'], ['x']))
w, c, pc, mac = start('P', 'Q'); pc.say('a/shop'); mac.say('a/diary'); go(pc, mac); pc.erase('a/diary'); go(mac, pc); mac.rename('diary'); go(mac, pc)
check('PC erases a text of Mac, then the projects are taken apart', (on(pc), on(mac)), (['shop'], []))
w, c, pc, mac = start('P', 'P'); pc.say('d/fri'); pc.say('o/old'); go(pc, mac); mac.say('d/mon'); mac.end('d/fri', 'd/mon'); mac.end('o/old', 'forgot'); go(mac, pc); mac.rename('shop'); pc.rename('shop'); go(pc, mac)
check('both computers take the same new name', (on(pc), on(mac)), (['mon'], ['mon']))
w, c, pc, mac = start('P', 'P'); pc.say(x); go(pc, mac); mac.end(x, 'forgot'); n = m.Cloud(); move(pc, n); pc.say(x); pc.sync(); move(mac, n); go(pc, mac)
check('Mac brings an unsent forgetting to another cloud', (on(pc), on(mac)), (['x'], ['x']))
w, c, pc, mac = start('P', 'P'); go(pc, mac); mac.say('a/z'); pc.say(x); go(pc, mac); pc.say('a/late'); pc.sync(); mac.sync(); mac.end(x, 'forgot'); mac.say('a/z2'); mac.sync(); n = m.Cloud(); move(pc, n); move(mac, n); go(pc, mac)
check('PC opens the new cloud with an old copy of the Mac column', (on(pc), on(mac)), (['late', 'z', 'z2'],) * 2)
w, c, pc, mac = start('P', 'P'); mac.say(x); go(pc, mac); pc.erase(x); n = m.Cloud(); move(pc, n); move(mac, n); go(pc, mac)
check('erased in the old cloud while Mac was off, Mac joins the new cloud', (on(pc), on(mac), sorted(n.rows)), ([], [], []))
w, c, pc, mac, lap = start('P', 'P', 'P'); mac.say(x); go(pc, mac, lap); lap.erase(x); n = m.Cloud(); move(pc, n); move(mac, n); move(lap, n); go(pc, mac, lap)
check('only the last computer to join knows of the erasure', (on(pc), on(mac), on(lap), sorted(n.rows)), ([], [], [], []))
w, c, pc, mac = start('P', 'P', link=False); pc.files = {x: 'on'}; mac.files = {x: 'forgot'}; pc.link(); mac.link(); go(pc, mac)
check('forgotten on Mac before connecting, still used on PC', (on(pc), on(mac)), (['x'], ['x']))
w, c, pc, mac = start('P', 'P'); pc.say(x); go(pc, mac); mac.end(x, 'forgot'); go(mac, pc); old = m.PC(w, 'P', c); old.files = {x: 'on'}; old.link(); go(pc, mac, old)
check('files of an old backup do not undo a forgetting', (on(pc), on(mac), on(old)), ([], [], []))
w, c, pc, mac = start('P', 'P'); pc.say(x); go(pc, mac); pc.erase(x); old = m.PC(w, 'P', c); old.files = {x: 'on'}; old.link(); go(pc, mac, old)
check('files of an old backup do not undo an erasure', (on(pc), on(mac), on(old), sorted(c.rows)), ([], [], [], []))
pc.say(x); go(pc, mac, old); check('said again right after erasing', (on(pc), on(mac)), (['x'], ['x']))
w, c, pc, mac = start('P', 'P'); pc.say(x); go(pc, mac); mac.erase(x); pc.erase(x); go(pc, mac); pc.say(x); go(pc, mac); mac.pending and [mac.post(t, k) for t, k in mac.pending]; go(mac, pc)
check('both erase, then PC says it again', (on(pc), on(mac)), (['x'], ['x']))
w, c, pc, mac = start('P', 'P'); pc.say(x); go(pc, mac); pc.end(x, 'forgot'); pc.join({x: 'on'}); go(pc, mac)
check('an import does not undo my own forgetting', (on(pc), on(mac)), ([], []))
w, c, pc, mac = start('P', 'P'); pc.say(x, 1); go(pc, mac); mac.relabel(x, 30, note=True); go(mac, pc); pc.relabel(x, 20, note=True); go(pc, mac)
check('PC changes a date Mac had set', tuple(m.view(p.rows(), p.marks)[x][1] for p in (pc, mac)), (20, 20))
w, c, pc, mac = start('P', 'P'); pc.say(x); go(pc, mac); pc.keep_shared(x); go(pc, mac)
check('knowledge already shared cannot be kept here', x in pc.keep, False)
w, c, pc, mac = start('P', 'Q'); pc.say('a/shop'); go(pc, mac); mac.say('a/diary'); mac.end('a/shop', 'a/diary'); go(mac, pc); mid = on(pc); mac.rename('diary'); go(mac, pc)
check('what the other project ended is back', (mid, on(pc), on(mac)), (['diary'], ['shop'], ['diary']))
w, c, pc, mac = start('P', 'P'); pc.say(x); pc.say('b/x'); go(pc, mac); mac.erase(x); go(pc, mac)
check('the same text under two topics is erased', (on(pc), on(mac), sorted(c.rows)), ([], [], []))
w, c, pc, mac = start('P', 'P'); pc.say(x); pc.say('a/y'); go(pc, mac); pc.end(x, 'a/y'); mac.end('a/y', x); go(pc, mac)
check('opposite tidying keeps one', (on(pc) == on(mac), len(on(pc))), (True, 1))
w, c, pc, mac = start('P', 'P'); pc.say(x); go(pc, mac); mac.keep_new('a/mine', x); go(mac, pc); first = (on(pc), on(mac)); mac.release('a/mine'); go(mac, pc)
check('kept here, then released', (first, on(pc), on(mac)), ((['x'], ['mine']), ['mine'], ['mine']))
sys.exit(bool(bad) and not m.D)
