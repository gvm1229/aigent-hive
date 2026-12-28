"""Read the state table of README.md. Fails on a missing, repeated or unknown cell."""
from itertools import product
from pathlib import Path

HERE = {"있음": "present", "없음": "absent", "읽기 불가": "unreadable"}
MARK = {"없음": "none", "보류": "held", "표시": "kept"}
COLUMNS = [(b, c) for b in (True, False) for c in ("content", "none", "deleted")]
HEAD = ["기준 O, 클라우드 O", "기준 O, 클라우드 X", "기준 O, 삭제", "기준 X, 클라우드 O", "기준 X, 클라우드 X", "기준 X, 삭제"]
ACTIONS = {"비교": "compare", "전송": "send", "보류": "hold", "받기": "receive", "다시 받기": "receive-again", "그대로": "nothing", "건너뛰기": "skip"}


def load(path=Path(__file__).with_name("README.md")):
    lines = path.read_text(encoding="utf-8").split("\n## 표\n", 1)[1].split("\n## ", 1)[0].strip().split("\n\n", 1)[0].splitlines()
    rows = [[cell.strip() for cell in line.strip("|").split("|")] for line in lines]
    if rows[0][2:] != HEAD: raise SystemExit("unexpected columns")
    table = {}
    for here, mark, *cells in rows[2:]:
        for name in MARK.values() if mark == "모두" else [MARK[mark]]:
            for column, cell in zip(COLUMNS, cells, strict=True):
                key = (HERE[here], *column, name)
                if key in table: raise SystemExit(f"cell given twice: {key}")
                table[key] = ACTIONS[cell]
    wanted = set(product(HERE.values(), (True, False), ("content", "none", "deleted"), MARK.values()))
    if missing := wanted - set(table): raise SystemExit(f"cells without an action: {sorted(missing)}")
    return table


if __name__ == "__main__":
    print(f"{len(load())} cells, one action each, none missing")
