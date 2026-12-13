"""Check the fixed Mathcad compatibility register against the active plan."""

from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]


def audit(baseline, plan, status):
    errors = []

    def require(condition, message):
        if not condition:
            errors.append(message)

    # Some IDs occur more than once. Only the original ordinal identifies a task.
    register = baseline.partition("## Шаблон проверки")[0]
    rows = re.findall(r"^- \[([ x])\] (.*)", register, re.M)
    require(len(rows) == 144, f"В реестре {len(rows)} строк вместо 144")
    opened = {i for i, (flag, _) in enumerate(rows, 1) if flag == " "}
    fixed = len(rows) - len(opened)
    groups = {}
    mapped = set()
    for group, numbers, remaining in re.findall(
        r"^\| \[(A\d\d)\..*?\| ([\d, ]+) \| (\d+) \|$", plan, re.M
    ):
        ids = [int(value) for value in numbers.split(",")]
        require(group not in groups, f"{group} повторяется в карте")
        for number in ids:
            require(1 <= number <= len(rows), f"{group} неизвестный №{number:03}")
            require(number not in mapped, f"№{number:03} повторяется в карте")
            mapped.add(number)
        groups[group] = set(ids)
        count = len(groups[group] & opened)
        require(int(remaining) == count, f"{group} открыто {count}, записано {remaining}")
    require(set(groups) == {f"A{i:02}" for i in range(1, 13)}, "Нарушена карта A01–A12")
    require(len(mapped) == 38, "В карте должно быть 38 позиций аудита 0.6.40")
    require(not opened - mapped, f"В карте отсутствуют открытые пункты {sorted(opened - mapped)}")

    # Closed groups must disappear from both entry points. The priority
    # list may be shorter, while navigation covers every open group once.
    active = {name for name, ids in groups.items() if ids & opened}
    def group_links(heading):
        section = plan.partition("## " + heading + "\n")[2].partition("\n## ")[0]
        links = re.findall(r"^\| \[(A\d\d) ·", section, re.M)
        require(len(links) == len(set(links)), f"Повтор группы в разделе {heading}")
        return links
    navigation = group_links("Навигация по открытым группам")
    require(set(navigation) == active, f"Проверьте навигацию {sorted(active ^ set(navigation))}")
    queue = group_links("Следующая группа")
    require(not active or bool(queue), "Нет следующей группы")
    require(set(queue) <= active, f"В очереди закрытые или неизвестные группы {sorted(set(queue)-active)}")

    def check_id(number, code):
        if 1 <= number <= len(rows):
            require(rows[number - 1][1].startswith("**" + code + " "),
                    f"№{number:03} идентификатор {code} расходится с реестром")

    group = None
    criteria = set()
    for line in plan.splitlines():
        heading = re.match(r"^### (A\d\d)\.", line)
        if heading:
            group = heading[1]
        entry = re.match(r"^- \[([ x])\] \*\*№(\d+) · ([A-Z][A-Z0-9]*-\d+)", line)
        if entry:
            number = int(entry[2])
            require(number not in criteria, f"№{number:03} повторяется в критериях")
            criteria.add(number)
            require(number in groups.get(group, set()), f"№{number:03} неверная группа {group}")
            require((entry[1] == " ") == (number in opened), f"№{number:03} неверная отметка")
            check_id(number, entry[3])
    require(not opened - criteria, f"Нет критериев для {sorted(opened - criteria)}")

    accepted = set()
    for text, code in re.findall(r"^\| [^|]+\| №(\d+) · ([A-Z][A-Z0-9]*-\d+)", plan, re.M):
        number = int(text)
        check_id(number, code)
        require(number not in accepted, f"№{number:03} дважды учтён в приёмке")
        accepted.add(number)
    mismatch = accepted ^ (mapped - opened)
    require(not mismatch, f"Расхождение таблицы закрытых пунктов {sorted(mismatch)}")

    done = sorted(name for name, ids in groups.items() if not ids & opened)
    n = len(done)
    version = re.search(r"Текущая опубликованная сборка — (\d+\.\d+\.\d+)",status)
    if version:
        line = next((s for s in plan.splitlines() if s.startswith("Текущая проверенная сборка")), "")
        require(f"list-rs-{version[1]}-windows-x64.zip" in line, "Версии STATUS.md и BACKLOG.md расходятся")
    else:
        errors.append("В STATUS.md нет текущей версии")
    def percent(a, b):
        return f"{100 * a / b:.1f}".replace(".", ",") + "%"

    progress = f"{fixed} из 144 пунктов ({percent(fixed, 144)})"
    headline = f"закрыты {n} из 12 ({percent(n, 12)}), открыты {12 - n}"
    require(headline in plan and progress in plan, "Обновите сводку BACKLOG.md")
    tail = status.partition("## Оставшаяся работа")[2]
    require(progress in tail, "Обновите долю выполненных пунктов в STATUS.md")
    require(re.search(rf"\b{len(opened)} оставш\w+ пункт\w* входят в {12 - n} открытых групп", tail),
            f"STATUS.md должен показывать {len(opened)} открытых пунктов в {12 - n} группах")
    require(f"Закрыты {n} из 12 рабочих групп" in tail, "Обновите группы в STATUS.md")
    for name, line in (
        ("BACKLOG.md", next((s for s in plan.splitlines() if s.startswith("Текущая проверенная сборка")), "")),
        ("STATUS.md", next((s for s in tail.splitlines() if s.startswith("Закрыты ")), "")),
    ):
        require(sorted(re.findall(r"\bA\d\d\b", line)) == done,
                f"{name} проверьте список закрытых групп {done}")
    return errors, f"Группы — {headline}. Реестр — {progress}. Осталось {len(opened)}."


if __name__ == "__main__":
    files = ("docs/BACKLOG-BASELINE.md", "docs/BACKLOG.md", "STATUS.md")
    errors, summary = audit(*((ROOT / path).read_text(encoding="utf-8") for path in files))
    print(summary)
    if errors:
        sys.exit("\n".join(errors))
