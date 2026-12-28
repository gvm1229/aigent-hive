"""Fixed orders the random runs rarely reach."""
import sys; import importlib; sys.argv = ['x', '0', '0'] + sys.argv[1:]
import model as m
def pair(): m.PC.ids = 0; return m.Cloud(), m.PC('P'), m.PC('P')
# 1. a restatement in a new cloud must survive an ending written before it
c, a, b = pair(); a.say('x'); a.sync(c); b.sync(c)
for i in range(9): a.say('fill%d' % i); a.sync(c); a.end('fill%d' % i, 'forgot'); a.sync(c)
for i in range(9): c.erased['fill%d' % i] = c.next(); [c.rows.pop(k) for k in list(c.rows) if k[2] == 'fill%d' % i]; a.mine.pop('fill%d' % i, None)
a.sync(c); b.sync(c); a.end('x', 'forgot'); a.sync(c); n = m.Cloud(); tr = m.replay(c, n)
for q in (a, b): q.seen = tr(q.seen); [x.update(seen=tr(x['seen'])) for x in q.mine.values()]
b.sync(n); b.say('x'); b.sync(n); a.sync(n); print('new cloud:', a.local.get('x'), b.local.get('x'), 'want on on')
# 2. an answer kept on this computer never hides the other computer's answer there
c, a, b = pair(); b.say('x'); b.sync(c); a.sync(c); a.say('mine', keep=True); a.end('x', 'mine'); a.sync(c); b.sync(c)
print('kept answer:', a.local, b.local, 'rows naming it:', [k for k, r in c.rows.items() if r['off'] == 'mine' or k[2] == 'mine'])
# 3. the ending must vanish with the fact that replaced it
c, a, b = pair(); a.say('x'); a.sync(c); b.sync(c); b.say('y'); b.end('x', 'y'); b.sync(c); a.sync(c); print('before:', a.local); b.leave(c, 'app-2'); a.sync(c); print('apart:', a.local, b.local)
