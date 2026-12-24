#!/usr/bin/env python3
"""After `git push --tags`: finish the release without watching it.

Points the Homebrew tap and the Scoop bucket at the new version, each as soon
as its zip is on the tag's GitHub release, then waits for the tag's workflows
and says how each went. Nothing big is downloaded: the checksum is the one the
build made, and must be the one GitHub works out for the file it serves.

A build that hangs, or whose machine went away or never came, is started
again, `RETRIES` times at most. One that failed by itself isn't.

    packaging/release/finish.py            # the version in Cargo.toml
    packaging/release/finish.py 0.19.0

Safe to run again: what's already done is left alone.
"""

import calendar
import json
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OWNER = "ManofJELLO"
REPO = f"{OWNER}/fishsticks-and-custard"
WORKFLOWS = {"package", "macos-app", "windows-app", "deb"}
EVERY = 20
GIVE_UP = 120 * 60
RETRIES = 2
# A step that goes on for longer than this hangs (the longest usually take
# 17 minutes: Arch's build; Windows' 13, with nothing cached).
HANGS = 30 * 60
HANGS_IN = {"windows-app": 20 * 60}
# What GitHub says when it was the machine, not the build.
NO_MACHINE = ("not acquired by Runner", "lost communication with the server")


def out(*cmd, cwd=None):
    return subprocess.run(cmd, cwd=cwd, check=True, capture_output=True, text=True).stdout


def say(text):
    print(time.strftime("%H:%M:%S"), text, flush=True)


def checksum(tag, name):
    """`name`'s SHA-256 once it's on the release, else None."""
    try:
        assets = json.loads(out("gh", "release", "view", "-R", REPO, tag, "--json", "assets"))["assets"]
    except subprocess.CalledProcessError:
        return None  # no release yet
    up = {a["name"]: a.get("digest") or "" for a in assets if a.get("state", "uploaded") == "uploaded"}
    if not up.get(name) or f"{name}.sha256" not in up:
        return None
    made = out("gh", "release", "download", "-R", REPO, tag, "-p", f"{name}.sha256", "-O", "-").split()[0].lower()
    if up[name] != f"sha256:{made}":
        sys.exit(f"{name}: the build's checksum is {made}, but GitHub has {up[name]}")
    return made


def swap(text, pattern, new):
    text, n = re.subn(pattern, lambda m: m[1] + new + m[2], text, flags=re.M)
    if n != 1:
        sys.exit(f"{pattern!r} found {n} times, not once")
    return text


def cask(text, version, sha):
    text = swap(text, r'^(  version ").*(")$', version)
    return swap(text, r'^(  sha256 ").*(")$', sha)


def scoop(text, version, sha):
    text = swap(text, r'^(    "version": ").*(",)$', version)
    text = swap(text, r'^(    "license": ").*(",)$', "AGPL-3.0-only")
    text = swap(text, r'^(            "url": ").*(",)$',
                f"https://github.com/{REPO}/releases/download/v{version}/FishsticksAndCustard-{version}-windows-x64.zip")
    return swap(text, r'^(            "hash": ").*(")$', sha)


def publish(repo, file, edit, version, sha):
    with tempfile.TemporaryDirectory() as tmp:
        out("git", "clone", "-q", "--depth=1", f"git@github.com:{OWNER}/{repo}.git", tmp)
        path = Path(tmp) / file
        new = edit(path.read_text(), version, sha)
        if new == path.read_text():
            return say(f"{repo}: already at {version}")
        path.write_text(new)
        if path.suffix == ".json":
            json.loads(new)
        out("git", "commit", "-qam", f"fishsticks-and-custard {version}", cwd=tmp)
        if not out("git", "log", "-1", "--format=%ae", cwd=tmp).strip().endswith("@users.noreply.github.com"):
            sys.exit(f"{repo}: the commit isn't by a GitHub noreply address; not pushed")
        out("git", "push", "-q", cwd=tmp)
    say(f"{repo}: now at {version} ({sha[:12]}…)")


def hangs(run):
    """The step of `run` that has gone on for too long, if one has."""
    most = HANGS_IN.get(run["workflowName"], HANGS)
    for job in json.loads(out("gh", "run", "view", "-R", REPO, str(run["databaseId"]), "--json", "jobs"))["jobs"]:
        for step in job["steps"] if job["status"] == "in_progress" else []:
            if step["status"] == "in_progress" and step["startedAt"] > "2":
                began = calendar.timegm(time.strptime(step["startedAt"], "%Y-%m-%dT%H:%M:%SZ"))
                if time.time() - began > most:
                    return step["name"]
    return None


def start_again(run, stopped):
    """Start `run`, which is over, again if that may help. True if it did."""
    ident = str(run["databaseId"])
    if run["conclusion"] == "success" or run["attempt"] > RETRIES:
        return False
    if (run["databaseId"], run["attempt"]) in stopped:
        why = "it hung"
    elif any(w in out("gh", "run", "view", "-R", REPO, ident) for w in NO_MACHINE):
        why = "no machine for it, or it went away"
    else:
        return False
    out("gh", "run", "rerun", "-R", REPO, ident, "--failed")
    say(f"{run['workflowName']}: {why}; started again ({run['attempt']} of {RETRIES})")
    return True


def main():
    version = sys.argv[1] if len(sys.argv) > 1 else re.search(r'^version = "(.*)"', (ROOT / "Cargo.toml").read_text(), re.M)[1]
    tag = f"v{version}"
    todo = [
        (f"FishsticksAndCustard-{version}.zip", "homebrew-tap", "Casks/fishsticks-and-custard.rb", cask),
        (f"FishsticksAndCustard-{version}-windows-x64.zip", "scoop-bucket", "bucket/fishsticks-and-custard.json", scoop),
    ]
    told, stopped, end = {}, set(), time.monotonic() + GIVE_UP
    while time.monotonic() < end:
        try:
            done = look(tag, version, todo, told, stopped)
        except (subprocess.CalledProcessError, json.JSONDecodeError) as e:
            # The network, or GitHub for a moment: it all can be done again.
            why = (getattr(e, "stderr", None) or str(e)).strip().splitlines()
            say(f"trying again: {why[-1] if why else e}")
            done = None
        if done is not None:
            return done
        time.sleep(EVERY)
    say(f"{tag}: gave up waiting")
    return 1


def look(tag, version, todo, told, stopped):
    """Do what can be done now. The exit status once it's all over, else None."""
    for item in list(todo):
        name, repo, file, edit = item
        if sha := checksum(tag, name):
            publish(repo, file, edit, version, sha)
            todo.remove(item)
    runs = json.loads(out("gh", "run", "list", "-R", REPO, "--branch", tag, "--limit", "20",
                          "--json", "workflowName,status,conclusion,databaseId,attempt"))
    # Newest first: a rerun replaces the one before it.
    for r in reversed(runs):
        this = (r["databaseId"], r["attempt"])
        if r["workflowName"] not in WORKFLOWS:
            continue
        if r["status"] != "completed":
            told.pop(r["workflowName"], None)
            if r["status"] == "in_progress" and this not in stopped and (step := hangs(r)):
                say(f"{r['workflowName']}: {step} hangs; stopping it ({r['databaseId']})")
                out("gh", "api", "-X", "POST", f"repos/{REPO}/actions/runs/{r['databaseId']}/force-cancel")
                stopped.add(this)
        elif told.get(r["workflowName"]) != (*this, r["conclusion"]):
            if start_again(r, stopped):
                told.pop(r["workflowName"], None)
                continue
            told[r["workflowName"]] = (*this, r["conclusion"])
            say(f"{r['workflowName']}: {r['conclusion']} ({r['databaseId']})")
    if WORKFLOWS <= told.keys():
        bad = [w for w in WORKFLOWS if told[w][2] != "success"]
        if bad or not todo:
            say(f"{tag}: " + (f"FAILED: {', '.join(bad)}" if bad else "everything is out"))
            return int(bool(bad))
    return None


if __name__ == "__main__":
    sys.exit(main())
