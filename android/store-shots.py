#!/usr/bin/env python3
"""Google Play's screenshots in other languages: phone, 7" and 10" tablet, four screens each.

    android/store-shots.py <emulator serial> <output dir> LANG...      (python3 tools/store/shots.py play <output dir> files them)

A local server where alice is on a trial with demo items and a shared Family vault (as apple/mac-store-shots.sh), and
the debug app (`ABIS=arm64-v8a PROFILE=dev TASK=assemblePlayDebug android/build.sh`, installed here) signed in to it
through its screens in English. Then, for each size (`wm size`/`wm density`) and language, the demo items get the
language's names (tools/store/demo.json), the app switches to it (`cmd locale set-app-locales`), and the screens are
<dir>/<size>/<lang>/1.png… (a run again skips the ones there): the items, Watchtower, New item and GitHub on a phone; beside the list on a tablet, GitHub,
Old forum in Watchtower, GitHub's editor and New item. Needs cargo and expect; uses port 7996 and a temporary folder."""
import html, json, os, re, shlex, shutil, subprocess, sys, tempfile, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PKG = "com.borodutch.plaintext.debug"
APK = os.path.join(ROOT, "android/app/build/outputs/apk/play/debug/app-play-debug.apk")
SIZES = {"phone": ("1080x1920", 420), "seven": ("1920x1080", 320), "ten": ("2560x1440", 320)}
LAUNCHER = "com.google.android.apps.nexuslauncher"
PORT, PASSWORD = 7996, "correct-horse-battery-42"
serial, out, langs = sys.argv[1], os.path.abspath(sys.argv[2]), sys.argv[3:]
adb = [os.path.join(os.environ.get("ANDROID_HOME", "/opt/homebrew/share/android-commandlinetools"), "platform-tools/adb"), "-s", serial]
tmp = tempfile.mkdtemp()
demo = json.load(open(os.path.join(ROOT, "tools/store/demo.json")))


def sh(*cmd, **kw):
    return subprocess.run(adb + ["shell", *cmd], capture_output=True, text=True, **kw).stdout


def pt(*args, who="alice"):
    """The CLI as alice (or the admin), answering its password prompts."""
    env = {**os.environ, "PT_PW": PASSWORD, "PLAINTEXT_HOME": os.path.join(tmp, who), "PLAINTEXT_KEYCHAIN": "file"}
    r = subprocess.run(["expect", os.path.join(tmp, "pt.exp"), os.path.join(ROOT, "target/debug/plaintext"), *args],
                       capture_output=True, text=True, env=env)
    if r.returncode:
        sys.exit(f"plaintext {' '.join(args)}: {r.stdout}{r.stderr}")
    return r.stdout


def nodes():
    """The screen's nodes: (text, content description, centre)"""
    for _ in range(3):
        sh("uiautomator", "dump", "/sdcard/ui.xml")
        x = subprocess.run(adb + ["exec-out", "cat", "/sdcard/ui.xml"], capture_output=True, text=True).stdout
        if "<node" in x:
            break
    for n in re.findall(r"<node [^>]*>", x):
        b = list(map(int, re.findall(r"\d+", re.search(r'bounds="([^"]*)"', n)[1])))
        yield (html.unescape(re.search(r' text="([^"]*)"', n)[1]), html.unescape(re.search(r'content-desc="([^"]*)"', n)[1]),
               ((b[0] + b[2]) // 2, (b[1] + b[3]) // 2), 'class="android.widget.EditText"' in n)


def find(label, timeout=30, last=False):
    end = time.time() + timeout
    while time.time() < end:
        hits = [c for t, d, c, _ in nodes() if label in (t, d)]
        if hits:
            return hits[-1 if last else 0]
        time.sleep(1)
    shot(os.path.join(out, "missing.png"))
    sys.exit(f"{label!r} isn't on screen (see {out}/missing.png)")


def tap(label, **kw):
    x, y = find(label, **kw)
    sh("input", "tap", str(x), str(y))
    time.sleep(1.5)


def advance(button, page):
    """Taps the button until the next page shows (a tap while the keyboard comes up can go astray)."""
    for _ in range(3):
        tap(button, last=True)
        end = time.time() + 10
        while time.time() < end:
            if any(page in (t, d) for t, d, *_ in nodes()):
                return
            time.sleep(1)
    find(page, 1)


def type_into(n, text):
    """Types into the screen's n-th text field."""
    for _ in range(30):
        fields = [c for *_, c, edit in nodes() if edit]
        if len(fields) > n:
            break
        time.sleep(1)
    else:
        shot(os.path.join(out, "missing.png"))
        sys.exit(f"no text field {n + 1} on screen (see {out}/missing.png)")
    sh("input", "tap", *map(str, fields[n]))
    sh("input", "text", text)
    time.sleep(1.5)


def shot(path):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    sh("screencap", "-p", "/sdcard/shot.png")
    subprocess.run(adb + ["pull", "/sdcard/shot.png", path], capture_output=True, check=True)


def t(lang, s):
    return json.load(open(os.path.join(ROOT, f"i18n/{lang}.json"))).get(s, s) if lang != "en" else s


def main():
    subprocess.run(["cargo", "build", "-q", "-p", "plaintext-server", "-p", "plaintext-cli"], cwd=ROOT, check=True)
    url = f"http://127.0.0.1:{PORT}"
    server = subprocess.Popen([os.path.join(ROOT, "target/debug/plaintext-server")], stdout=open(os.path.join(tmp, "server.log"), "w"),
                              stderr=subprocess.STDOUT, env={**os.environ, "PLAINTEXT_ADDR": f"127.0.0.1:{PORT}", "PLAINTEXT_DB": os.path.join(tmp, "db"),
                                                             "PLAINTEXT_URL": f"http://10.0.2.2:{PORT},{url}", "PLAINTEXT_TRIAL_DAYS": "14",
                                                             "PLAINTEXT_TRIAL_QUOTA_MB": "1024"})
    try:
        run(url)
    finally:
        # The emulator as it was, each step even if one before it fails: its size, the status bar, the launcher, and
        # the app signed out and back to the device's language.
        server.kill()
        for k in ("wm size reset", "wm density reset", "am broadcast -a com.android.systemui.demo -e command exit",
                  "settings put global sysui_demo_allowed 0", f"pm clear {PKG}", f"cmd locale set-app-locales {PKG} --locales ''"):
            sh(*k.split())
        try:
            launcher(True)
        except (SystemExit, subprocess.CalledProcessError) as e:
            print(e, file=sys.stderr)
        shutil.rmtree(tmp, ignore_errors=True)


def run(url):
    time.sleep(1)
    open(os.path.join(tmp, "pt.exp"), "w").write("""set timeout 60
spawn -noecho {*}$argv
expect {
  "Password for" { send "$env(PT_PW)\\r"; exp_continue }
  "New password:" { send "$env(PT_PW)\\r"; exp_continue }
  "Again:" { send "$env(PT_PW)\\r"; exp_continue }
  "Password: " { send "correct-horse-42\\r"; exp_continue }
  "otpauth" { send "JBSWY3DPEHPK3PXP\\r"; exp_continue }
  eof
}
lassign [wait] pid spawnid os code
exit $code
""")
    # The first account is the admin and has no plan: alice joins on an invite, so she's on the trial.
    pt("signup", "--server", url, "--username", "admin", who="admin")
    invite = re.search(r"--invite (\S+)", pt("user", "invite", who="admin"))[1]
    sk = re.search(r"A1-[A-Z0-9-]*", pt("signup", "--server", url, "--username", "alice", "--invite", invite))[0]
    pt("add", "GitHub", "--username", "octo.alice", "--url", "https://github.com", "--generate", "--tag", "work", "--totp")
    pt("add", "Google", "--username", "alice.martin@gmail.com", "--url", "https://accounts.google.com", "--generate")
    pt("add", "Northwind Bank", "--username", "alice.martin", "--url", "https://northwind.example", "--generate", "--tag", "finance")
    pt("add", "Netflix", "--username", "alice.martin@gmail.com", "--url", "https://netflix.com", "--generate")
    pt("add", "Figma", "--username", "alice@studio.example", "--url", "https://figma.com", "--generate", "--tag", "work")
    pt("add", "Home Wi-Fi", "--kind", "wifi", "--notes", "The router is in the hall cupboard.")
    pt("add", "Old forum", "--username", "alice", "--url", "http://forum.example", "--password")
    pt("rm", f"Plaintext (127.0.0.1:{PORT})")  # the login signup saved: a local address doesn't belong in the shots
    pt("vault", "create", "Family")
    pt("add", "Disney+", "--username", "family.martin@gmail.com", "--url", "https://disneyplus.com", "--generate", "--vault", "Family")
    pt("add", "Electricity", "--username", "martin.home", "--url", "https://power.example", "--generate", "--vault", "Family", "--tag", "bills")

    # The debug app, signed in afresh, in English, at a phone's size, with the status bar at 9:41.
    subprocess.run(adb + ["install", "-r", APK], capture_output=True, check=True)
    sh("pm", "clear", PKG)
    sh("settings", "put", "global", "sysui_demo_allowed", "1")
    size("phone")
    sh("cmd", "locale", "set-app-locales", PKG, "--locales", "en")
    sh("am", "start", "-n", f"{PKG}/com.borodutch.plaintext.MainActivity")
    find("Sign in", 90)
    advance("Sign in", "My own server")
    tap("My own server")
    type_into(0, f"http://10.0.2.2:{PORT}")
    advance("Continue", "Enter Secret Key")
    type_into(0, "alice")
    advance("Enter Secret Key", "Enter your Secret Key")
    type_into(0, sk)
    advance("Continue", "Enter your password")
    type_into(0, PASSWORD)
    tap("Sign in", last=True)
    for _ in range(30):  # biometric unlock: "Not now", or "Continue" on an emulator without a fingerprint
        texts = {x for x, *_ in nodes()}
        if "Not now" in texts or "Continue" in texts:
            tap("Not now" if "Not now" in texts else "Continue")
            break
        time.sleep(1)
    find("GitHub", 60)

    prev = "en"
    for name in SIZES:
        # A language whose four are already in <dir> (from a run the emulator didn't finish) isn't taken again.
        todo = [l for l in langs if not all(os.path.exists(os.path.join(out, name, l, f"{i}.png")) for i in range(1, 5))]
        if todo:
            size(name)
        for lang in todo:
            for c in subprocess.run(["python3", os.path.join(ROOT, "tools/store/demo.py"), prev, lang, "--family"],
                                    capture_output=True, text=True, check=True).stdout.splitlines():
                pt(*shlex.split(c)[1:-1])  # "pt …" without its ">/dev/null"
            prev = lang
            sh("cmd", "locale", "set-app-locales", PKG, "--locales", lang)
            time.sleep(3)
            # Back to the items, fresh: Home, then the app again, which also syncs the new names.
            sh("input", "keyevent", "KEYCODE_HOME")
            sh("am", "start", "-n", f"{PKG}/com.borodutch.plaintext.MainActivity")
            screens(name, lang)


def size(name):
    """The screen size, and what goes with it: on a tablet no launcher, whose taskbar would sit under the app (turning
    it off or on can crash System UI once, whose dialog goes), and the status bar's demo mode at 9:41 again."""
    s, density = SIZES[name]
    launcher(name == "phone")
    sh("wm", "size", s)
    sh("wm", "density", str(density))
    time.sleep(3)
    for demo_cmd in (["clock", "-e", "hhmm", "0941"], ["battery", "-e", "level", "100", "-e", "plugged", "false"],
                     ["network", "-e", "wifi", "show", "-e", "level", "4", "-e", "fully", "true"], ["network", "-e", "mobile", "hide"],
                     ["network", "-e", "nosim", "hide"], ["notifications", "-e", "visible", "false"]):
        sh("am", "broadcast", "-a", "com.android.systemui.demo", "-e", "command", *demo_cmd)
    time.sleep(1)


def launcher(on):
    if ("enabled=3" not in sh("dumpsys", "package", LAUNCHER)) != on:  # 3: disabled by the user
        sh("pm", "enable" if on else "disable-user", LAUNCHER)
        time.sleep(5)
        for _ in range(3):
            if any("keeps stopping" in t for t, *_ in nodes()):
                tap("Close app")
            time.sleep(2)


def screens(name, lang):
    d = os.path.join(out, name, lang)
    items, watchtower, new = t(lang, "Items"), t(lang, "Watchtower"), t(lang, "New item")
    tap(items, last=True)
    # A pull on the list: back to its top, and a sync that brings the demo items' new names.
    x, y = find(t(lang, "Search"), 30)
    for _ in range(2):
        sh("input", "swipe", str(x), str(y + 150), str(x), str(y + 1000), "300")
        time.sleep(3)
    if name == "phone":
        time.sleep(2)
        shot(f"{d}/1.png")
        tap(watchtower)
        time.sleep(2)
        shot(f"{d}/2.png")
        tap(items, last=True)
        tap(new)
        time.sleep(2)
        shot(f"{d}/3.png")
        sh("input", "keyevent", "KEYCODE_BACK")
        time.sleep(1)
        tap("GitHub")
        find("octo.alice")
        time.sleep(2)
        shot(f"{d}/4.png")
        sh("input", "keyevent", "KEYCODE_BACK")
    else:
        tap("GitHub")
        find("octo.alice")
        time.sleep(2)
        shot(f"{d}/1.png")
        tap(watchtower)
        forum = demo[lang]["forum"]
        for _ in range(3):  # below the tiles when their labels are long: scroll Watchtower's list to it
            if any(forum in (t, d) for t, d, *_ in nodes()):
                break
            x, _ = find(t(lang, "Weak"))
            h = int(SIZES[name][0].split("x")[1])
            sh("input", "swipe", str(x), str(h * 8 // 10), str(x), str(h * 4 // 10), "400")
            time.sleep(1.5)
        tap(forum, last=True)
        time.sleep(2)
        shot(f"{d}/2.png")
        tap(items, last=True)
        tap("GitHub")
        tap(t(lang, "Edit"))
        time.sleep(2)
        shot(f"{d}/3.png")
        sh("input", "keyevent", "KEYCODE_BACK")
        time.sleep(1)
        tap(new)
        time.sleep(2)
        shot(f"{d}/4.png")
        sh("input", "keyevent", "KEYCODE_BACK")
    time.sleep(1)


if __name__ == "__main__":
    main()
