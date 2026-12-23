#!/usr/bin/env python3
"""Writes the files the tests of my-mail-ical compare its counting with.

    python3 make.py rules [count] [seed] > rules.txt     needs python3-dateutil
    python3 make.py zones [count] [seed] > zones.txt     needs nothing but Python's own zoneinfo

Both are calculations that share no code with the crate. The files are kept in the repository, so that the tests need
no Python; they are made again by hand when a kind of rule is added.
"""

import datetime as dt
import random
import signal
import sys

DAYS = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
MOST = 14


def some(source, low, high, most):
    return sorted(source.sample(range(low, high + 1), source.randint(1, most)))


def signed(source, low, high, most):
    return [n if source.random() < 0.7 else -n for n in some(source, low, high, most)]


def random_rule(source):
    """A rule as pairs. Left out is what dateutil means in another way than RFC 5545: weeks of the year with an
    interval, with positions, or without a day of the week."""
    frequency = source.choices(
        ["YEARLY", "MONTHLY", "WEEKLY", "DAILY", "HOURLY", "MINUTELY", "SECONDLY"],
        [6, 6, 4, 3, 1, 1, 1],
    )[0]
    rule = {"FREQ": frequency}
    chance = source.random
    if chance() < 0.5:
        rule["INTERVAL"] = source.choice([2, 3, 4, 5, 7, 10, 13])
    large = frequency in ("YEARLY", "MONTHLY")
    if chance() < 0.35:
        rule["BYMONTH"] = some(source, 1, 12, 4)
    if chance() < 0.4 and frequency != "WEEKLY":
        rule["BYMONTHDAY"] = signed(source, 1, 31, 6)
    if chance() < 0.55:
        days = source.sample(DAYS, source.randint(1, 4))
        if large and chance() < 0.5:
            top = 5 if frequency == "MONTHLY" or "BYMONTH" in rule else 53
            days = [f"{source.choice([1, 1, -1, 2, -2, 3, 4, 5, top, -top])}{day}" for day in days]
        rule["BYDAY"] = days
    if frequency not in ("DAILY", "WEEKLY", "MONTHLY") and chance() < 0.1:
        rule["BYYEARDAY"] = signed(source, 1, 366, 8)
    if frequency == "YEARLY" and chance() < 0.2:
        rule.pop("INTERVAL", None)
        # Not 52 and 53: dateutil puts 2022-01-01 into week 53 of 2021, which had 52. The unit tests compare
        # those with ISO 8601 itself.
        rule["BYWEEKNO"] = signed(source, 1, 51, 4)
        rule["BYDAY"] = source.sample(DAYS, source.randint(1, 3))
    if chance() < 0.2:
        rule["BYHOUR"] = some(source, 0, 23, 3)
    if chance() < 0.15:
        rule["BYMINUTE"] = some(source, 0, 59, 3)
    if chance() < 0.08:
        rule["BYSECOND"] = some(source, 0, 59, 2)
    selects = [name for name in rule if name.startswith("BY")]
    if selects and "BYWEEKNO" not in rule and chance() < 0.25:
        rule["BYSETPOS"] = signed(source, 1, 5, 2)
    if chance() < 0.3:
        rule["WKST"] = source.choice(DAYS)
    return rule


def rules(count, seed):
    from dateutil.rrule import rrulestr

    def give_up(*_):
        raise TimeoutError

    signal.signal(signal.SIGALRM, give_up)
    source = random.Random(seed)
    made = 0
    while made < count:
        rule = random_rule(source)
        start = dt.datetime(source.randint(1995, 2030), 1, 1) + dt.timedelta(
            days=source.randint(0, 365), seconds=source.randint(0, 86399)
        )
        if rule["FREQ"] == "WEEKLY" and "BYSETPOS" in rule:
            # dateutil counts the positions of the first week from the start on. RFC 5545 says "starts at the
            # beginning of the interval"; the two agree when the start is there.
            week_start = DAYS.index(rule.get("WKST", "MO"))
            start -= dt.timedelta(days=(start.weekday() - week_start) % 7)
            start = start.replace(hour=0, minute=0, second=0)
        text = ";".join(
            f"{name}={','.join(map(str, value)) if isinstance(value, list) else value}"
            for name, value in rule.items()
        )
        found = []
        # What is never met takes dateutil for ever: the end is far enough for a rule that is met at all.
        years = {"SECONDLY": 0, "MINUTELY": 1, "HOURLY": 5}.get(rule["FREQ"], 60)
        end = start + dt.timedelta(days=365 * years + 2)
        # Some hours and seconds are never met by an interval; dateutil then says so or never comes back.
        signal.setitimer(signal.ITIMER_REAL, 0.5)
        try:
            for at in rrulestr(f"{text};UNTIL={end:%Y%m%dT%H%M%S}", dtstart=start):
                if at > start:
                    found.append(at)
                if len(found) == MOST:
                    break
        except (TimeoutError, ValueError):
            continue
        finally:
            signal.setitimer(signal.ITIMER_REAL, 0)
        is_whole = len(found) < MOST
        made += 1
        times = ",".join(f"{at:%Y%m%dT%H%M%S}" for at in found)
        print(f"{start:%Y%m%dT%H%M%S}|{text}|{end:%Y%m%dT%H%M%S}|{int(is_whole)}|{times}")


def zones(count, seed):
    import zoneinfo

    source = random.Random(seed)
    names = sorted(
        name
        for name in zoneinfo.available_timezones()
        if "/" in name and not name.startswith(("Etc/", "posix/", "right/", "SystemV/"))
    )
    utc = dt.timezone.utc
    for _ in range(count):
        name = source.choice(names)
        zone = zoneinfo.ZoneInfo(name)
        # Half of them close to a change of the clocks, where it is hard.
        at = dt.datetime(source.randint(1975, 2036), 1, 1, tzinfo=utc)
        at += dt.timedelta(minutes=source.randint(0, 366 * 1440))
        if source.random() < 0.7:
            for _ in range(400):
                after = at + dt.timedelta(days=1)
                if at.astimezone(zone).utcoffset() != after.astimezone(zone).utcoffset():
                    at += dt.timedelta(minutes=source.randint(0, 1440))
                    break
                at = after
        shown = at.astimezone(zone).replace(tzinfo=None)
        shown += dt.timedelta(minutes=source.choice([0, 0, 0, 30, 60, -60]))
        # `fold=0` is the first of two, and what is skipped is counted with the offset before.
        moment = shown.replace(tzinfo=zone, fold=0).astimezone(utc)
        print(f"{name}|{shown:%Y%m%dT%H%M%S}|{moment:%Y%m%dT%H%M%SZ}")


if __name__ == "__main__":
    kind = sys.argv[1]
    number = int(sys.argv[2]) if len(sys.argv) > 2 else 600
    {"rules": rules, "zones": zones}[kind](number, int(sys.argv[3]) if len(sys.argv) > 3 else 1)
