"""Fixed orders for model.py: the findings of both reviews, the new risks of one shared
notebook, and every defect put in on purpose. Exit code 1 when an order breaks."""
import copy, random, sys
import model as m
from model import Bad, Crash, Fact, Run, World, swap


def world(n=2, stage=3, link=True, repo=("R0",) * 4):
    w = World(n)
    for p, r in zip(w.pc, repo): p.folders = {"a%d" % p.i: r}; p.stage = stage
    return w, w.pc
def C(p): return "I-a%d" % p.i
def see(p, c=None): return {t for _, t in p.shown(c or C(p))}
def cloud(w, k=0, live=False): return {b[2] for p, (_, b) in w.clouds[k].it.items() if p[0] == "c" and b and (b[4] == "on" or not live)}
def all_sync(w, k=4):
    for _ in range(k):
        for p in w.pc: p.sync(); p.send_all()                      # the user answers "send"
def linked(n=2):
    """Computers whose user said "same project" on each one after the first."""
    w, pc = world(n)
    for p in pc: p.write(C(p), "own%d" % p.i, "t%d" % p.i)
    all_sync(w)
    for p in pc[1:]: p.link(C(p), pc[0].num[C(pc[0])])
    all_sync(w); return w, pc
def fact(p, c, t): return next(x for x in p.facts[c].values() if x.t == t)
def mark(p, c, t): x = fact(p, c, t); p.facts[c][x.id] = x.but(keep=True); p.w.keptt.add(t)


# ---- first review
def a1_rows_skipped_by_an_older_part_arrive_later():
    w, (a, b) = world(); b.stage = 2; a.write(C(a), "k", "t1"); a.sync(); b.reg.add(C(b)); b.sync(); b.stage = 3; b.sync()
    b.link(C(b), a.num[C(a)]); b.sync(); return see(b) == {"t1"}
def a2_killed_at_every_step_of_a_link_and_a_split():
    for k in range(1, 22):
        w, (a, b) = world(); a.write(C(a), "k", "t1"); b.write(C(b), "j", "t2")
        for act in (lambda: None, lambda: b.link(C(b), a.num[C(a)]), lambda: b.unlink(C(b))):
            a.sync(); act()
            try: b.sync(k)
            except Crash: pass
            all_sync(w)
        if see(a) != {"t1", "t2"} or see(b) != {"t1", "t2"} or a.num[C(a)] == b.num[C(b)]: return False
    return True
def a3_an_old_list_deletes_nothing():
    w, (a, b) = linked(); a.reg.discard(C(a)); a.last = 0; all_sync(w); ok = see(b) == {"t0", "t1"} == cloud(w)
    a.reg.add(C(a)); all_sync(w); return ok and see(a) == {"t0", "t1"}
def a4_a_skipped_run_keeps_the_question():
    w, (a, b) = world(); b.write("G", "z", "g0"); b.sync(); a.write(C(a), "k", "t1"); a.fresh = True; a.sync()
    a.numbad = True; a.sync(); a.numbad = False; a.sync(); return "t1" not in cloud(w)
def a5_the_same_fact_on_both_sides_then_an_edit():
    for forget in (False, True):
        w, (a, b) = world()
        for p in (a, b): p.write(C(p), "k", "t1")
        all_sync(w); b.link(C(b), a.num[C(a)]); all_sync(w)
        if not see(a) == see(b) == {"t1"}: return False
        if forget: a.forget(C(a), "k")
        else: a.write(C(a), "k", "t2")
        all_sync(w); b.unlink(C(b)); all_sync(w)
        if not see(a) == see(b) == (set() if forget else {"t2"}): return False
    return True
def a6_stated_again_after_the_other_side_forgot():
    w, (a, b) = linked(); a.forget(C(a), "own1"); all_sync(w)
    if see(b) != {"t0"}: return False
    b.write(C(b), "own1", "t1"); all_sync(w); return see(a) == see(b) == {"t0", "t1"}
def a7_an_answer_with_a_kept_side_leaves_the_other_computer_alone():
    w, (a, b) = linked(); b.write(C(b), "k", "spaces"); b.sync(); a.write(C(a), "k", "tabs"); mark(a, C(a), "tabs"); a.sync()
    v = [x for x in a.current(C(a)) if x.k == "k"]; a.settle("k", v, fact(a, C(a), "tabs")); all_sync(w)
    return "spaces" in see(b) and "tabs" not in cloud(w)

# ---- second review
def b1_no_project_page_goes_up_with_an_answer():
    w, (a, b) = world(stage=0); a.write("G", "k", "g1"); a.page = C(a); a.sync(); return cloud(w) == {"g1"}
def b2_a_moved_global_fact_stays_on_the_other_computer():
    w, (a, b) = world(stage=0); a.write("G", "k", "t1"); all_sync(w); x = fact(a, "G", "t1")
    n = Fact(C(a), "moved", "t1"); a.facts[C(a)] = {n.id: n}; a.facts["G"][x.id] = x.but(st="dep", rep=n.id); all_sync(w); return see(b, "G") == {"t1"}
def b3_send_all_leaves_a_marked_fact():
    w, (a, b) = world(); b.write("G", "z", "g0"); b.sync(); a.write("G", "k", "t1"); mark(a, "G", "t1"); a.sync(); a.new_state(); a.write("G", "j", "t2"); a.sync()
    held = {i for _, i in a.held}; a.send_all(); a.sync(); return fact(a, "G", "t2").id in held and cloud(w) == {"g0", "t2"}
def b4_an_old_answer_outlives_a_disconnect():
    w, (a, b) = world(stage=0); a.write("G", "k", "t1"); a.held.add(("G", fact(a, "G", "t1").id)); w.keptt.add("t1"); w.answered.add("t1"); a.stage = 1
    held = a.migrate(); a.cloud = 1; a.new_state(); a.held = set() if "held-lost-on-disconnect" in m.BUG else held; a.write("G", "j", "t2"); a.sync(); return cloud(w, 1) == {"t2"}
def b5_a_marked_fact_that_ended_takes_nothing_along():
    w, (a, b) = linked()
    for c in ("G", C(a)):
        a.write(c, "own0", "x" + c); all_sync(w); x = fact(a, c, "x" + c)
        y = Fact(c, "own0", "y" + c, [x.id], True); w.keptt.add(y.t); a.facts[c][x.id] = x.but(st="sup", rep=y.id); a.facts[c][y.id] = y
        a.sync(); w.expired.add(y.t); del a.facts[c][y.id]; all_sync(w)
    return "xG" in see(b, "G") and "x" + C(a) in see(b)
def b6_an_edit_after_a_damaged_folder_deletes_nothing():
    w, (a, b) = linked(); a.facts[C(a)] = {}; a.write(C(a), "k", "t5"); all_sync(w); return see(a) == see(b) == {"t0", "t1", "t5"}
def b7_nothing_of_a_project_before_the_first_yes():
    w, (a, b) = world(); a.stage = 1; a.consent = None; a.write(C(a), "k", "t1"); a.sync(); a.stage = 3; a.sync(); a.consent = "no"; a.sync()
    if w.clouds[0].it: return False
    a.consent = "yes"; a.sync(); return cloud(w) == {"t1"}
def b8_a_held_project_fact_waits():
    w, (a, b) = world(); b.write("G", "z", "g0"); b.sync(); a.write(C(a), "k", "t1"); a.sync(); a.sync(); first = cloud(w); a.send_all(); a.sync(); return first == {"g0"} and "t1" in cloud(w)
def b9_the_same_text_waiting_here_is_not_public():
    w, (a, b) = world(); b.write("G", "z", "g0"); b.sync(); v = [Fact("G", k, "t1") for k in "kq"]; v[0].keep = True; w.keptt.add("t1")
    a.facts["G"] = {x.id: x for x in v}; a.sync(); return a.settle("k", v, v[1]).keep
def b10_a_promoted_fact_keeps_its_mark():
    w, (a, b) = world(); a.write(C(a), "k", "t1"); mark(a, C(a), "t1"); a.promote(fact(a, C(a), "t1")); a.sync(); return "t1" not in cloud(w)
def b11_a_waiting_link_does_not_keep_the_old_answer_alive():
    w, (a, b) = world(); a.write("G", "k", "t1"); all_sync(w); a.write("G", "k", "t2"); mark(a, "G", "t2"); y = fact(a, "G", "t2")
    n = Fact("G", "k", "t3", [y.id]); a.facts["G"][y.id] = y.but(st="sup", rep=n.id); a.facts["G"][n.id] = n; all_sync(w); return see(b, "G") == {"t3"}
def b12_the_replacement_goes_up_first():
    for k in range(1, 12):
        w, (a, b) = world(); a.write("G", "k", "t1"); all_sync(w); a.write("G", "k", "t2")
        try: a.sync(k)
        except Crash: pass
        b.sync()
        if not see(b, "G"): return False
    return True

# ---- what one shared notebook adds
def c1_both_computers_answer_at_the_same_time():
    w, (a, b) = world(); a.write(C(a), "k", "t1"); b.write(C(b), "j", "t2"); all_sync(w); x, y = a.num[C(a)], b.num[C(b)]
    a.link(C(a), y); b.link(C(b), x); all_sync(w); return a.num[C(a)] == b.num[C(b)] and see(a) == see(b) == {"t1", "t2"}
def c2_a_third_computer_moves_along():
    w, (a, b, c) = world(3)
    for p in w.pc: p.write(C(p), "o%d" % p.i, "t%d" % p.i)
    all_sync(w); c.link(C(c), b.num[C(b)]); all_sync(w); b.link(C(b), a.num[C(a)]); all_sync(w); return see(a) == see(b) == see(c) == {"t0", "t1", "t2"}
def c3_a_wrong_yes_then_a_split_loses_nothing():
    w, (a, b) = linked(); b.unlink(C(b)); all_sync(w); one = see(a) == see(b) == {"t0", "t1"}
    own = {x[1][2] for p, x in w.clouds[0].it.items() if p[0] == "c" and p[1] == b.num[C(b)]} == {"t0", "t1"}
    a.write(C(a), "new", "a2"); b.forget(C(b), "own0"); all_sync(w); return one and own and see(a) == {"t0", "t1", "a2"} and see(b) == {"t1"}
def c4_the_others_go_on_after_one_split():
    w, (a, b, c) = linked(3); b.unlink(C(b)); a.write(C(a), "new", "a2"); all_sync(w); return "a2" in see(c) and "a2" not in see(b) and a.num[C(a)] == c.num[C(c)]
def c5_a_copied_user_folder_shares_the_notebook():
    w, (a, b) = world(); a.write(C(a), "k", "t1"); a.sync(); q = copy.deepcopy(a, {id(w): w}); q.i = 2; w.pc.append(q); c = C(a)
    q.write(c, "x", "q1"); a.write(c, "y", "a1"); all_sync(w); return see(a, c) == see(q, c) == {"t1", "q1", "a1"}
def c6_a_lost_numbers_file_and_a_second_yes():
    w, (a, b) = linked(); n = a.num[C(a)]; b.num = {}; b.left = {}; b.write(C(b), "k", "t5"); all_sync(w); apart = b.num[C(b)] != n and see(a) == {"t0", "t1"}
    b.link(C(b), n); all_sync(w); return apart and see(a) == see(b) == {"t0", "t1", "t5"}
def c7_another_folder_does_not_inherit_the_old_comparison():
    w, (a, b) = linked(); n = a.num[C(a)]; old = fact(b, C(b), "t1").out(); b.write(C(b), "own1", "t7"); all_sync(w)
    d = "I-second"; b.unlink(C(b)); b.folders["second"] = "R0"; y = m.inward(d, old); b.reg.add(d); b.facts[d] = {y.id: y}; b.num[d] = n; b.sync()
    return ("c", n, old[0]) in b.conf and "t1" not in see(a)        # a question, not an old answer sent as a change
def c8_the_same_path_with_the_projects_swapped():
    w, (a, b) = world(); a.folders = {"app": "P"}; b.folders = {"app": "Q", "p": "P"}
    a.write("I-app", "k", "same"); b.write("I-app", "k", "same"); b.write("I-p", "x", "t2"); all_sync(w); b.link("I-p", a.num["I-app"]); all_sync(w)
    ids = [i for d in b.facts.values() for i in d]; return see(b, "I-p") == {"same", "t2"} and see(b, "I-app") == {"same"} and len(ids) == len(set(ids))
def c9_the_same_fact_marked_here_and_public_there():
    for t in ("t%d" % i for i in range(8)):
        w, (a, b) = world(); a.write(C(a), "k", t); a.sync(); b.write(C(b), "k", t); x = fact(b, C(b), t); b.facts[C(b)][x.id] = x.but(keep=True)
        b.sync(); b.link(C(b), a.num[C(a)]); all_sync(w)
        if sum(1 for p in w.clouds[0].it if p[0] == "c") != 1 or see(a) != {t} or not b.facts[C(b)][x.id].live(): return False
    return True
def c10_an_ended_fact_is_not_received_again():
    w, (a, b) = linked(); w.expired.add("t0"); a.facts[C(a)] = {i: x for i, x in a.facts[C(a)].items() if x.t != "t0"}; all_sync(w); first = a.last; a.sync()
    return first == a.last != 0 and all(x.t != "t0" for x in a.facts[C(a)].values())
def c11_different_answers_wait_for_the_user():
    w, (a, b) = world(); a.write(C(a), "k", "t1"); b.write(C(b), "k", "t2"); all_sync(w); b.link(C(b), a.num[C(a)]); all_sync(w)
    if not see(a) == see(b) == {"t1", "t2"}: return False
    v = sorted(a.current(C(a)), key=lambda x: x.id); a.settle("k", v, v[0]); all_sync(w); return see(a) == see(b) == {v[0].t}

def c12_two_moves_that_point_at_each_other():
    w, (a, b) = world(); a.write(C(a), "k", "t1"); b.write(C(b), "j", "t2"); all_sync(w); x, y = a.num[C(a)], b.num[C(b)]; it = w.clouds[0].it
    for old, to in ((x, y), (y, x)): it["intro", old] = (it["intro", old][0], {"joined": to})       # sent in the same moment
    a.num[C(a)], b.num[C(b)] = y, x; all_sync(w); return a.num[C(a)] == b.num[C(b)] and see(a) == see(b) == {"t1", "t2"}

def b13_a_moved_mark_of_test39_does_not_arrive():
    w, (a, b) = world(stage=0); a.stage = -1; a.write("G", "k", "t1"); all_sync(w); x = fact(a, "G", "t1")
    n = Fact(C(a), "moved", "t1"); a.facts[C(a)] = {n.id: n}; a.facts["G"][x.id] = x.but(st="dep", rep=n.id); all_sync(w)
    v = w.clouds[0].v; b.sync(); b.sync(); return see(b, "G") == {"t1"} and v == w.clouds[0].v
def b14_an_edit_cut_off_by_test39_waits_for_the_new_fact():
    w, (a, b) = world(stage=0); a.stage = -1; a.write("G", "k", "t1"); all_sync(w); a.write("G", "k", "t2"); x = fact(a, "G", "t1"); it = w.clouds[0].it
    p = ("c", "G", x.id); w.clouds[0].v += 1; it[p] = (w.clouds[0].v, x.out()); b.sync(); first = see(b, "G")      # only the mark went up
    all_sync(w); return first == {"t1"} and see(b, "G") == {"t2"}

def c13_two_moves_from_one_notebook_come_to_rest():
    w, (a, b, c, d) = world(4)
    for p in w.pc: p.write(C(p), "o%d" % p.i, "t%d" % p.i)
    all_sync(w); b.link(C(b), a.num[C(a)]); all_sync(w); a.link(C(a), c.num[C(c)]); b.link(C(b), d.num[C(d)]); all_sync(w); v = w.clouds[0].v; all_sync(w)
    return v == w.clouds[0].v and see(a) >= {"t0", "t1", "t2"} and see(b) >= {"t0", "t1", "t3"}

def c14_a_fact_stated_again_survives_an_interrupted_upload():
    for k in range(3, 9):
        for t in ("t%d" % i for i in range(2, 22)):
            w, (a, b) = linked(); c = C(a); a.write(c, "k", t); all_sync(w); a.write(c, "k", "u"); a.write(c, "k", t)
            try: a.sync(k)
            except Crash: pass
            b.sync(); all_sync(w)
            if t not in see(a) or t not in see(b): return False
    return True


tests = [(n, f) for n, f in list(globals().items()) if n[0] in "abc" and n[1:2].isdigit()]
DEFECTS = """no-final-filter no-moved-check upload-unmarks held-lost-on-disconnect gone-replacement-passes missing-means-deleted
no-first-question no-gate no-inherit-keep send-kept skip-drops-held no-hold-after-loss unmarked-is-public promote-drops-mark chain-one-step old-order
not-turned-back groups-not-compared base-of-another-folder joined-ignored ring-not-solved unlink-keeps-state twins-joined forgets-one-twin marks-taken-blindly moves-fight""".split()


def go():
    bad = []
    for n, f in tests:
        try: ok = f()
        except Bad as e: ok = str(e)
        if ok is not True: bad.append(n if ok is False else "%s (%s)" % (n, ok))
    return bad


if __name__ == "__main__":
    broken = go(); print(len(tests), "fixed orders, broken:", broken)
    for d in DEFECTS: m.BUG.clear(); m.BUG.add(d); print(d, "->", go())
    sys.exit(bool(broken))
