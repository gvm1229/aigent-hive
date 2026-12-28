"""Fixed orders for model.py: the findings of the reviews, the rules of one notebook per project name,
and every defect put in on purpose. Defects run side by side, 60 seconds each at most. Exit code 1
when an order breaks or a defect is not found."""
import copy, os, random, subprocess, sys
import model as m
from model import Bad, Crash, Fact, Run, World, swap


def world(n=2, stage=3, repo=("R0",) * 4, root=False):
    w = World(n)
    for p, r in zip(w.pc, repo):
        p.folders = {"u%d/app" % p.i: r}; p.stage = stage; p.reg.add(C(p))
        if root: p.root = {C(p): r}
    return w, w.pc
def C(p): return "I-u%d/app" % p.i
def see(p, c=None): return {t for _, t in p.shown(c or C(p))}
def cloud(w, k=0): return {b[2] for p, (_, b) in w.clouds[k].it.items() if p[0] == "c" and b}
def all_sync(w, k=4):
    for _ in range(k):
        for p in w.pc: p.sync(); p.send_all()                      # the user answers "send"
def linked(n=2, **kw):
    """The folders have the same name, so nobody is asked anything."""
    w, pc = world(n, **kw)
    for p in pc: p.write(C(p), "own%d" % p.i, "t%d" % p.i)
    all_sync(w); return w, pc
def fact(p, c, t): return next(x for x in p.facts[c].values() if x.t == t)
def mark(p, c, t): x = fact(p, c, t); p.facts[c][x.id] = x.but(keep=True); p.w.keptt.add(t)
def wrong(p, name="app-2"): p.sync(); p.rename(C(p), name, True)
TWO = ("R0", "R1", "R1", "R1")


# ---- first and second review: global knowledge and marks
def a1_rows_skipped_by_an_older_part_arrive_later():
    w, (a, b) = world(); b.stage = 2; a.write(C(a), "k", "t1"); a.sync(); b.sync(); none = not see(b); b.stage = 3; b.sync(); return none and see(b) == {"t1"}
def a3_an_old_list_deletes_nothing():
    w, (a, b) = linked(); a.reg.discard(C(a)); a.last = 0; all_sync(w); ok = see(b) == {"t0", "t1"} == cloud(w)
    a.reg.add(C(a)); all_sync(w); return ok and see(a) == {"t0", "t1"}
def a4_a_skipped_run_keeps_the_question():
    w, (a, b) = world(); a.write(C(a), "k", "t1"); a.held = {(C(a), fact(a, C(a), "t1").id)}; a.sync(); a.numbad = True; a.sync(); a.numbad = False; a.sync(); return "t1" not in cloud(w)
def a7_an_answer_with_a_kept_side_leaves_the_other_computer_alone():
    w, (a, b) = linked(); b.write(C(b), "k", "spaces"); b.sync(); a.write(C(a), "k", "tabs"); mark(a, C(a), "tabs"); a.sync()
    v = [x for x in a.current(C(a)) if x.k == "k"]; a.settle("k", v, fact(a, C(a), "tabs")); all_sync(w)
    return "spaces" in see(b) and "tabs" not in cloud(w)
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
def b8_an_old_answer_about_a_project_fact_waits():
    w, (a, b) = world(); a.write(C(a), "k", "t1"); a.held = {(C(a), fact(a, C(a), "t1").id)}; a.sync(); a.sync(); first = cloud(w); a.send_all(); a.sync(); return first == set() and "t1" in cloud(w)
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
def b13_a_moved_mark_of_test39_does_not_arrive():
    w, (a, b) = world(stage=0); a.stage = -1; a.write("G", "k", "t1"); all_sync(w); x = fact(a, "G", "t1")
    n = Fact(C(a), "moved", "t1"); a.facts[C(a)] = {n.id: n}; a.facts["G"][x.id] = x.but(st="dep", rep=n.id); all_sync(w)
    v = w.clouds[0].v; b.sync(); b.sync(); return see(b, "G") == {"t1"} and v == w.clouds[0].v
def b14_an_edit_cut_off_by_test39_waits_for_the_new_fact():
    w, (a, b) = world(stage=0); a.stage = -1; a.write("G", "k", "t1"); all_sync(w); a.write("G", "k", "t2"); x = fact(a, "G", "t1"); it = w.clouds[0].it
    p = ("c", "G", x.id); w.clouds[0].v += 1; it[p] = (w.clouds[0].v, x.out()); b.sync(); first = see(b, "G")      # only the mark went up
    all_sync(w); return first == {"t1"} and see(b, "G") == {"t2"}
# ---- one notebook for one name
def c1_the_same_name_meets_without_a_question():
    w, (a, b) = linked(); return see(a) == see(b) == {"t0", "t1"}
def c2_a_reinstalled_computer_gets_everything_back():
    w, (a, b) = linked(); q = m.PC(w, 1); q.folders = b.folders; q.reg.add(C(b)); w.pc[1] = q; all_sync(w); return see(q) == {"t0", "t1"}
def c3_a_lost_numbers_file_changes_nothing():
    w, (a, b) = linked(); b.num = {}; b.name = {}; b.said = set(); b.write(C(b), "k", "t5"); all_sync(w); return see(a) == see(b) == {"t0", "t1", "t5"}
def c4_another_path_and_another_name_meet_by_one_command():
    w, (a, b) = world(); b.folders = {"u1/other": "R0"}; c = "I-u1/other"; a.write(C(a), "k", "t1"); b.write(c, "j", "t2"); all_sync(w)
    apart = see(b, c) == {"t2"}; b.sync(); b.rename(c, "app"); all_sync(w); return apart and see(a) == see(b, c) == {"t1", "t2"}
def c5_a_clearly_different_repository_asks_first():
    w, (a, b) = linked(repo=TWO, root=True); first = see(a) == {"t0"} and see(b) == {"t1"} and cloud(w) == {"t0"}
    b.rename(C(b), "app-2"); all_sync(w); return first and see(b) == {"t1"} and see(a) == {"t0"} and cloud(w) == {"t0", "t1"}
def c6_two_folders_of_one_computer_with_one_name():
    w, (a, b) = world(); a.folders["v/app"] = "R1"; a.write(C(a), "k", "t1"); a.write("I-v/app", "k", "t2"); all_sync(w)
    return see(a) == {"t1"} == see(b) and see(a, "I-v/app") == {"t2"}
def c7_a_copied_user_folder_shares_the_notebook():
    w, (a, b) = world(); a.write(C(a), "k", "t1"); a.sync(); q = copy.deepcopy(a, {id(w): w}); q.i = 2; w.pc.append(q); c = C(a)
    q.write(c, "x", "q1"); a.write(c, "y", "a1"); all_sync(w); return see(a, c) == see(q, c) == {"t1", "q1", "a1"}
def c8_different_answers_wait_for_the_user():
    w, (a, b) = world(); a.write(C(a), "k", "t1"); b.write(C(b), "k", "t2"); all_sync(w)
    if not see(a) == see(b) == {"t1", "t2"}: return False
    v = sorted(a.current(C(a)), key=lambda x: x.id); a.settle("k", v, v[0]); all_sync(w); return see(a) == see(b) == {v[0].t}
def c9_the_same_fact_marked_here_and_public_there():
    w, (a, b) = world(); a.write(C(a), "k", "t"); b.write(C(b), "k", "t"); x = fact(b, C(b), "t"); b.facts[C(b)][x.id] = x.but(keep=True); all_sync(w)
    return len([1 for p in w.clouds[0].it if p[0] == "c"]) == 1 and see(a) == {"t"} and b.facts[C(b)][x.id].live()
def c10_an_ended_fact_is_not_received_again():
    w, (a, b) = linked(); w.expired.add("t0"); a.facts[C(a)] = {i: x for i, x in a.facts[C(a)].items() if x.t != "t0"}; all_sync(w); first = a.last; a.sync()
    return first == a.last != 0 and all(x.t != "t0" for x in a.facts[C(a)].values())
def c11_a_fact_stated_again_survives_an_interrupted_upload():
    for k in range(3, 9):
        for t in ("t%d" % i for i in range(2, 22)):
            w, (a, b) = linked(); c = C(a); a.write(c, "k", t); all_sync(w); a.write(c, "k", "u"); a.write(c, "k", t)
            try: a.sync(k)
            except Crash: pass
            b.sync(); all_sync(w)
            if t not in see(a) or t not in see(b): return False
    return True
def c12_another_folder_does_not_inherit_the_old_comparison():
    w, (a, b) = linked(); a.write(C(a), "k", "v1"); all_sync(w); old = fact(b, C(b), "v1"); a.write(C(a), "k", "v2"); b.unread = {C(b)}; all_sync(w); b.unread = set()
    d = "I-w/app"; b.folders = {"w/app": "R0"}; y = m.inward(d, old.out()); b.reg.add(d); b.facts[d] = {y.id: y}; b.num = {}; b.sync(); all_sync(w)
    return see(a) >= {"v2"} and "v1" not in see(a) and "v1" not in see(b, d)
def c13_a_restored_list_deletes_nothing():
    w, (a, b) = linked(); a.reg.discard(C(a)); a.last = 0; all_sync(w); ok = see(b) == {"t0", "t1"} == cloud(w); a.reg.add(C(a)); all_sync(w); return ok and see(a) == {"t0", "t1"}

# ---- exact copies, first comparison
def d1_copies_are_not_replaced_by_each_other():
    """Both computers scan again and tidy at the same time, and a third one joins later."""
    for t in ("t%d" % i for i in range(20)):
        w, (a, b, c) = world(3); c.consent = "no"
        for p in (a, b): p.write(C(p), "k", t)
        all_sync(w, 2); a.tidy(C(a)); b.tidy(C(b)); all_sync(w); c.consent = "yes"; all_sync(w)
        if not see(a) == see(b) == see(c) == {t}: return False
    return True
def d2_a_choice_and_a_tidy_at_the_same_moment():
    """The new answer arrived, its marks did not yet; the other computer tidies; a third one joins later."""
    for t in ("t%d" % i for i in range(8)):
        for k in range(3, 9):
            w, (a, b, c) = world(3); c.consent = "no"; a.write(C(a), "k", t); all_sync(w); a.write(C(a), "k", "u"); a.write(C(a), "k", t)
            try: a.sync(k)
            except Crash: pass
            b.sync(); b.tidy(C(b)); all_sync(w); c.consent = "yes"; all_sync(w)
            if t not in see(a) or t not in see(b) or t not in see(c): return False
    return True
def d3_forgetting_ends_every_copy():
    w, (a, b) = world(); a.write(C(a), "k", "t"); b.write(C(b), "k", "t"); all_sync(w); a.forget(C(a), "k"); all_sync(w); return not see(a) and not see(b)
def d4_forgotten_apart_then_together_again_asks():
    w, (a, b) = linked(); b.sync(); b.rename(C(b), "mine"); all_sync(w); b.forget(C(b), "own0"); all_sync(w); b.rename(C(b), "app"); b.sync(); b.sync()
    return "t0" in see(a) and len(b.conf) == 1

# ---- a wrong link taken apart
def e1_each_project_has_its_own_again():
    w, (a, b) = linked(repo=TWO); a.write(C(a), "later", "a2"); b.write(C(b), "later", "b2"); all_sync(w); mixed = see(a) == {"t0", "t1", "a2", "b2"} == see(b)
    wrong(b); all_sync(w); return mixed and see(a) == {"t0", "a2"} and see(b) == {"t1", "b2"} and cloud(w) == {"t0", "t1", "a2", "b2"}
def e2_what_the_other_side_replaced_or_forgot_is_back():
    for who in (0, 1):
        w, (a, b) = linked(repo=TWO); a.forget(C(a), "own1"); b.write(C(b), "own0", "b2"); all_sync(w); lost = "t1" not in see(b) and "t0" not in see(a)
        wrong(w.pc[who]); all_sync(w)
        if not lost or see(a) != {"t0"} or see(b) != {"t1", "b2"}: return False
    return True
def e3_what_this_side_ended_stays_ended():
    for who in (0, 1):
        w, (a, b) = linked(repo=TWO); a.write(C(a), "own0", "a2"); b.forget(C(b), "own1"); all_sync(w); wrong(w.pc[who]); all_sync(w)
        if see(a) != {"a2"} or see(b): return False
    return True
def e4_a_computer_that_was_off_the_whole_time():
    w, (a, b, d) = linked(3, repo=("R0", "R1", "R0")); d.write(C(d), "off", "d2"); a.write(C(a), "k", "a2")
    for p in (a, b): p.sync()
    wrong(b)
    for _ in range(3): a.sync(); b.sync()
    all_sync(w); return see(d) == see(a) == {"t0", "t2", "a2", "d2"} and see(b) == {"t1"}
def e5_two_computers_of_the_other_project():
    w, (a, b, d) = linked(3, repo=TWO); wrong(b); all_sync(w); wrong(d); all_sync(w); return see(a) == {"t0"} and see(b) == see(d) == {"t1", "t2"}
def e6_a_text_taken_from_the_other_side_goes_too():
    w, (a, b) = world(repo=TWO); a.write(C(a), "k", "t1"); b.write(C(b), "k", "t2"); all_sync(w); v = a.current(C(a)); a.settle("k", v, fact(a, C(a), "t2")); all_sync(w)
    one = see(a) == see(b) == {"t2"}; wrong(b); all_sync(w); return one and see(a) == {"t1"} and see(b) == {"t2"}
def e7_the_same_statement_of_both_stays_with_both():
    w, (a, b) = world(repo=TWO); a.write(C(a), "k", "same"); all_sync(w); b.write(C(b), "k", "same"); all_sync(w); wrong(b); all_sync(w); return see(a) == see(b) == {"same"}
def e8_edits_nobody_sent_yet_are_kept():
    w, (a, b) = linked(repo=TWO); b.write(C(b), "own1", "b2"); a.write(C(a), "own0", "a2"); b.rename(C(b), "app-2", True); all_sync(w); return see(a) == {"a2"} and see(b) == {"b2"}
def e9_killed_at_every_step():
    for k in range(1, 40):
        w, (a, b) = linked(repo=TWO); a.forget(C(a), "own1"); b.write(C(b), "own0", "b2"); all_sync(w); b.rename(C(b), "app-2", True)
        try: b.sync(k)
        except Crash: pass
        all_sync(w)
        if see(a) != {"t0"} or see(b) != {"t1", "b2"}: return False
    return True
def e10_an_old_backup_brings_no_stranger_back():
    w, (a, b) = linked(repo=TWO); old = {p.i: dict(p.facts[C(p)]) for p in w.pc}; wrong(b); all_sync(w)
    for p in w.pc: p.facts[C(p)].update(old[p.i]); p.base = {}; p.last = 0
    all_sync(w); return see(a) == {"t0"} and see(b) == {"t1"}
def e11_a_mistaken_undo_is_undone_by_the_old_name():
    w, (a, b) = linked(); b.write(C(b), "own0", "b2"); all_sync(w); wrong(b); all_sync(w); apart = see(a) == {"t0"} and see(b) == {"t1", "b2"}
    b.sync(); b.rename(C(b), "app"); all_sync(w); return apart and see(a) == see(b) == {"t1", "b2"}
def e12_another_cloud_in_between():
    w, (a, b) = linked(repo=TWO)
    for p in w.pc: p.cloud = 1; p.new_state()
    all_sync(w); wrong(b); all_sync(w); return see(a) == {"t0"} and see(b) == {"t1"} and {b_[2] for q, (_, b_) in w.clouds[1].it.items() if q[1] == "N:app" and b_} == {"t0"}

# ---- deleted for good
def f1_gone_everywhere_also_on_a_computer_that_was_off():
    w, (a, b) = linked(); a.write(C(a), "k", "secret"); all_sync(w); b.sync(); a.erase(fact(a, C(a), "secret")); a.sync(); a.sync(); b.sync(); all_sync(w)
    return "secret" not in cloud(w) and all(x.t != "secret" for p in w.pc for x in p.facts[C(p)].values()) and see(a) == see(b) == {"t0", "t1"}
def f2_a_lost_state_or_an_old_backup_does_not_bring_it_back():
    w, (a, b) = linked(); a.write(C(a), "k", "secret"); all_sync(w); old = dict(b.facts[C(b)]); a.erase(fact(a, C(a), "secret")); all_sync(w)
    b.facts[C(b)].update(old); b.new_state(); all_sync(w); return "secret" not in cloud(w) | see(a) | see(b)
def f3_also_in_a_notebook_the_folder_moved_to():
    w, (a, b) = linked(); a.write(C(a), "k", "secret"); all_sync(w); b.sync(); b.rename(C(b), "other"); all_sync(w); a.erase(fact(a, C(a), "secret")); all_sync(w)
    return "secret" not in cloud(w) | see(b)
def f4_said_again_later_it_stays():
    w, (a, b) = linked(); a.write(C(a), "k", "x1"); all_sync(w); a.erase(fact(a, C(a), "x1")); all_sync(w); b.write(C(b), "k", "x1"); all_sync(w); return "x1" in see(a) & see(b)
def f5_another_computer_finishes_it():
    for k in range(1, 12):
        w, (a, b) = linked(); a.write(C(a), "k", "secret"); all_sync(w); b.sync(); b.rename(C(b), "other"); all_sync(w); a.erase(fact(a, C(a), "secret"))
        try: a.sync(k)
        except Crash: pass
        if any(v[1] is None for v in w.clouds[0].it.values()): b.sync(); b.sync(); ok = "secret" not in cloud(w)
        else: ok = True
        if not ok: return False
    return True


tests = [(n, f) for n, f in list(globals().items()) if n[0] in "abcdef" and n[1:2].isdigit()]
DEFECTS = """no-final-filter no-moved-check upload-unmarks held-lost-on-disconnect gone-replacement-passes missing-means-deleted
no-first-question no-gate no-inherit-keep send-kept skip-drops-held no-hold-after-loss unmarked-is-public promote-drops-mark chain-one-step old-order
not-turned-back base-of-another-folder forgets-one-twin marks-taken-blindly copies-are-joined copies-are-joined-by-inner-number first-forget-wins no-question
said-again-not-mine ended-not-noted their-answer-is-mine undo-keeps-their-marks undo-takes-all leaves-its-knowledge leaves-its-marks keeps-their-text
erase-only-here erased-comes-back""".split()


def go():
    bad = []
    for n, f in tests:
        try: ok = f()
        except Exception as e: ok = "%s: %s" % (type(e).__name__, e)
        if ok is not True: bad.append(n if ok is False else "%s (%s)" % (n, ok))
    return bad


if __name__ == "__main__":
    if sys.argv[1:]: m.BUG.add(sys.argv[1]); print(go()); sys.exit()
    broken = go(); print(len(tests), "fixed orders, broken:", broken, flush=True)
    here, missed = os.path.dirname(os.path.abspath(__file__)), []
    runs = [(d, subprocess.Popen([sys.executable, "-B", __file__, d], stdout=subprocess.PIPE, text=True),
             subprocess.Popen([sys.executable, "-B", os.path.join(here, "model.py"), "0", "4000", "3", d], stdout=subprocess.PIPE, text=True)) for d in DEFECTS]
    for d, a, b in runs:
        try: found = a.communicate(timeout=60)[0].strip()
        except subprocess.TimeoutExpired: a.kill(); found = "stopped after 60 seconds"
        out = b.communicate(timeout=90)[0]; print(d, "-> fixed:", found[:300], "| random:", out.strip()[:200], flush=True)
        if found == "[]": missed.append(d)
    print(len(DEFECTS), "defects, not found by a fixed order:", missed); sys.exit(bool(broken or missed))
