#!/usr/bin/env python3
"""Build the UI's display-name and color lookup from a local PoB Gems.lua."""

import argparse
import re

GEM_RECORD = re.compile(r'^\t\["[^"]+"\] = \{\n(.*?)^\t\},?$', re.MULTILINE | re.DOTALL)
ATTRIBUTE_COLORS = {"strength": 1, "dexterity": 2, "intelligence": 3}


def extract_catalog(source):
    entries = {}
    for record in GEM_RECORD.findall(source):
        if "grants_active_skill = true" not in record:
            continue
        skill = re.search(r'^\t\tgrantedEffectId = "([A-Za-z0-9_-]+)",$', record, re.MULTILINE)
        name = re.search(r'^\t\tname = "([^"\\\t]+)",$', record, re.MULTILINE)
        if skill is None or name is None:
            raise ValueError("An active gem has an unrecognized skill ID or display name")
        colors = [color for tag, color in ATTRIBUTE_COLORS.items() if f"{tag} = true" in record]
        color = colors[0] if len(colors) == 1 else 4 if not colors else 0
        key = skill[1].lower()
        entry = (name[1], color)
        if entries.setdefault(key, entry) != entry:
            raise ValueError(f"Conflicting skill metadata for {key}")
    if not entries:
        raise ValueError("No active gems found")
    return sorted(entries.items())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("gem_data", type=argparse.FileType("r", encoding="utf-8"))
    parser.add_argument("--source", required=True, help="URL or revision for the input data")
    args = parser.parse_args()
    entries = extract_catalog(args.gem_data.read())
    print("# Skill display facts from Path of Building. Game data © Grinding Gear Games.")
    print(f"# {args.source}")
    print("# Lowercase GrantedEffect ID, English name, UI gem color.")
    for skill, (name, color) in entries:
        print(f"{skill}\t{name}\t{color}")


if __name__ == "__main__":
    main()
