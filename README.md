<p align="center"><img src="packaging/icons/custard-fish/custard-fish-color.svg" alt="The Custard Fish icon: a fish-shaped cake torn in two, with custard inside" width="128"></p>

# Custard Fish

A voice assistant for your Mac, your Windows PC or your Linux desktop (GNOME, KDE Plasma,
COSMIC, Hyprland, Sway or niri). Say *"custard fish"*, press a key or click its
icon in the menu bar or tray, then ask it something. It answers in a small popup and, if
you spoke, reads the reply aloud.

<p align="center"><img src="docs/images/popup-reply.png" alt="The popup showing a typed question and its reply" width="680"></p>

- **Talk or type.** Use the wake phrase, hold a key to talk, or type into the popup.
- **Uses the AI subscription you already have.** It works with Claude (through Claude
  Code), ChatGPT (through Codex), Google (through Antigravity), or OpenCode's free models.
  Nothing extra to pay for.
- **Asks before it acts.** Before running a command, writing a file or opening a web page,
  it shows you exactly what it wants to do and waits for you to answer. Your keys and
  passwords are off limits.
- **Your voice stays on your computer.** Speech recognition and the spoken voice run
  locally. Only the text of what you ask goes to the agent.
- **Remembers what matters.** It keeps a short list of facts about you between
  conversations. It's a plain file you can read, edit or delete.
- **Speaks 23 languages**, with a choice of voices for each. The menus and popup are in all 23 too.
- **Fits your desktop.** It takes its colours from your Qt or GTK theme (on a Mac, from
  the system), and comes in four styles: its own, or HyprCustard's neumorphic,
  neubrutalism and frosted acrylic.

## Contents

- [What you need](#what-you-need)
- [Install](#install)
- [Getting started](#getting-started)
- [When it asks first](#when-it-asks-first)
- [Showing it your screen](#showing-it-your-screen)
- [Dictation and reading aloud](#dictation-and-reading-aloud)
- [The tray icon](#the-tray-icon)
- [Keys and commands](#keys-and-commands)
- [Desktops](#desktops)
- [Choosing an agent](#choosing-an-agent)
- [Languages and voices](#languages-and-voices)
- [The wake phrase](#the-wake-phrase)
- [Recognising your voice](#recognising-your-voice)
- [Conversations and memory](#conversations-and-memory)
- [Bluetooth headsets](#bluetooth-headsets)
- [Privacy](#privacy)
- [Settings](#settings) and [where things are kept](#where-things-are-kept)
- [Troubleshooting](#troubleshooting)
- [Updating and uninstalling](#updating-and-uninstalling)

## What you need

- **A Mac with Apple Silicon** (M1 or newer) on macOS 13 Ventura or later, with
  [Homebrew](https://brew.sh). Speech recognition runs on the Mac's GPU.
- **Or Linux on a Wayland desktop:** GNOME, KDE Plasma, COSMIC, Hyprland, Sway or niri
  (see [Desktops](#desktops)). It doesn't run on X11. Packages are for Arch Linux and
  Arch-based distributions, Debian 13, Ubuntu 26.04, and Nix (NixOS, or Nix on any
  distribution), so far.
  The tray icon needs a tray: KDE, COSMIC and Sway have one, Hyprland and niri need a
  bar with one (such as Waybar's `tray` module), and GNOME needs the AppIndicator
  extension. It works without one too.
- **Or Windows 10 or 11** (64-bit): see [Windows](#windows). Speech recognition runs on the
  graphics card through its normal driver.
- **An account with one of the agents** (see [Choosing an agent](#choosing-an-agent)).
  Claude Code is the default. OpenCode needs no account at all.
- **For voice:** a microphone, and speakers or headphones. Typing works without either.
- **About 1 GB of disk** for the speech models.
- **On Linux, a graphics card with Vulkan drivers** makes speech recognition fast: AMD
  (`vulkan-radeon`), Intel (`vulkan-intel`) or NVIDIA (`nvidia-utils`, or `vulkan-nouveau`
  with the open driver). On Debian and Ubuntu, AMD and Intel's come in
  `mesa-vulkan-drivers`, and NVIDIA's driver packages include theirs.
- **Without a fast graphics card** speech is heard on the CPU, by a smaller and less
  accurate model (`cpu_model`). The app times this the first time it starts: if the graphics built
  into a laptop are too slow it uses the CPU too, and on a slow CPU it goes down to a
  smaller model again (`slow_cpu_model`). `fsc log` says what it chose, and why.

## Install

### macOS

1. **Install it with Homebrew:**

   ```sh
   brew install --cask manofjello/tap/custard-fish
   ```

2. **Install an agent and sign in.** For Claude, install the
   [Claude Code](https://claude.com/claude-code) CLI and run `claude` once to sign in. For
   the others, see [Choosing an agent](#choosing-an-agent).

3. **Download the speech models** (about 1 GB), then check them:

   ```sh
   fsc fetch-models
   /Applications/CustardFish.app/Contents/MacOS/fscd --self-test
   ```

   The self-test makes a sentence with the voice and transcribes it back. You won't
   hear it: it checks the models, not your speakers.

4. **Start it.** Open **Custard Fish** from Applications or Spotlight. A small
   fish appears in the menu bar. The first time you talk to it, macOS asks whether it may use
   the microphone: allow it.

5. **To start it when you log in,** add it in System Settings › General › Login Items.

The app isn't signed with an Apple developer ID, so after an update macOS may ask for
microphone access again.

### Windows

1. **Download and run** `CustardFish-<version>-windows-setup.exe` from the
   [latest release](https://github.com/ManofJELLO/custard-fish/releases). It
   isn't signed, so Windows may say it protected your PC: choose **More info**, then
   **Run anyway**.

2. **Choose which AI answers you:** Claude, Codex, Antigravity, OpenCode, or another agent
   that supports ACP (see [Choosing an agent](#choosing-an-agent)). If it isn't installed,
   Setup installs it and has you sign in. Codex and OpenCode run on Node.js, so they get a
   copy of their own inside the app's folder. To add another agent later, run Setup again.

3. **Choose what else it sets up.** It installs for you only, without an administrator
   prompt, and adds itself to the Start menu. It can also:
   - start the assistant when you sign in, and add a desktop icon
   - download the speech models (about 1 GB)
   - make the `claude` command work in terminals, if Claude is installed but isn't on
     your PATH
   - make the `fsc` command work in terminals

4. **Use it.** A small fish appears in the tray; Windows may tuck it under the **^** arrow,
   so drag it onto the taskbar to keep it in sight. Press **Alt+A** to type, or hold
   **Alt+Shift+A** to talk. If it can't hear you, turn on **Let desktop apps access your
   microphone** in Settings › Privacy & security › Microphone. Showing it your screen
   (Alt+S) is Linux-only for now. **Alt+Shift+D** dictates into the app you're in, and
   **Alt+Shift+S** reads the text you selected aloud (see
   [Dictation and reading aloud](#dictation-and-reading-aloud)).

**Without the installer:** unzip `CustardFish-<version>-windows-x64.zip` from the
same page to a folder you'll keep, such as one in your user folder (not Program Files: it
updates itself, so it needs to write there). Or use [Scoop](https://scoop.sh), which puts
`fsc` on your PATH and **Custard Fish** in the Start menu:

```powershell
scoop bucket add manofjello https://github.com/ManofJELLO/scoop-bucket
scoop install manofjello/custard-fish
```

Then install an agent and sign in (for Claude, run `claude` once), download the speech
models and check them. In PowerShell, in the unzipped folder (with Scoop, leave out each
`.\`):

```powershell
.\fsc.exe fetch-models
.\fscd.exe --self-test 2>&1 | % ToString
```

The self-test makes a sentence with the voice and transcribes it back. You won't hear it:
it checks the models, not your speakers.
Open `fscd.exe` to start it. To start it when you sign in, press Win+R, type
`shell:startup`, and put a shortcut to `fscd.exe` in the folder that opens.

It looks for a newer version when it starts and once a day, by asking GitHub for the latest
release. When there is one, the tray menu says **Update to …**: choose it to download the
new version, check it against the release's checksum, and restart into it. Set
`check = false` under `[updates]` in the settings to look only when you choose **Check for
updates**.

### Arch Linux

1. **Trust the package signing key:**

   ```sh
   curl -sL https://raw.githubusercontent.com/ManofJELLO/custard-fish/main/packaging/arch/custard-fish.asc \
     | sudo pacman-key --add -
   sudo pacman-key --lsign-key 3286286EB33C3D8E9B47D6EF0A83688698B6FA30
   ```

2. **Add the repository** to the end of `/etc/pacman.conf`:

   ```ini
   [custard-fish]
   Server = https://github.com/ManofJELLO/custard-fish/releases/download/repo
   ```

3. **Install it:**

   ```sh
   sudo pacman -Syu custard-fish
   ```

4. **Install an agent and sign in.** For Claude, install the
   [Claude Code](https://claude.com/claude-code) CLI and run `claude` once to sign in. For
   the others, see [Choosing an agent](#choosing-an-agent).

5. **Download the speech models** (about 1 GB, including a voice for your desktop's
   language), then check them:

   ```sh
   fsc fetch-models
   fscd --self-test
   ```

   The self-test makes a sentence with the voice and transcribes it back. You won't
   hear it: it checks the models, not your speakers.

6. **Set up the keys, and start it at login:**

   ```sh
   fsc setup-keys
   fsc autostart on
   ```

   Each shows what it will change in your desktop's settings and asks first. The keys
   are **Alt+A** to type, **Alt+Shift+A** to talk, **Alt+S** to show it your screen,
   **Alt+Shift+D** to dictate and **Alt+Shift+S** to read aloud; to use others, change `[keys]` in
   the [settings](#settings) and run `fsc setup-keys` again. On Hyprland, Sway, niri and
   COSMIC it also makes the popup float. To undo them: `fsc setup-keys --remove` and
   `fsc autostart off`. On Hyprland you can paste
   `/usr/share/custard-fish/hyprland/fsc.lua` into your config instead.

7. **Start it.** Run `fscd`, or open **Custard Fish** from your app launcher. A
   small fish appears in your tray.

### Debian and Ubuntu

Packages for Debian 13 (trixie) and Ubuntu 26.04 LTS, on x86_64. (Ubuntu 24.04's Qt is
too old for the popup.)

1. **Add the repository and its signing key.** On Ubuntu, write `ubuntu26.04` in place
   of `debian13`, both times:

   ```sh
   sudo curl -fsSLo /etc/apt/keyrings/custard-fish.asc \
     https://github.com/ManofJELLO/custard-fish/releases/download/debian13/custard-fish.asc
   sudo tee /etc/apt/sources.list.d/custard-fish.sources > /dev/null <<'EOF'
   Types: deb
   URIs: https://github.com/ManofJELLO/custard-fish/releases/download/
   Suites: debian13/
   Signed-By: /etc/apt/keyrings/custard-fish.asc
   EOF
   ```

   The key is the same one as the Arch repository's, with the fingerprint
   `3286286EB33C3D8E9B47D6EF0A83688698B6FA30`.

2. **Install it:**

   ```sh
   sudo apt update
   sudo apt install custard-fish
   ```

   To install a single version without the repository, download its `.deb` for your
   system from the [releases](https://github.com/ManofJELLO/custard-fish/releases)
   and run `sudo apt install ./custard-fish_*.deb`. It won't update itself
   then.

3. **From here it's the same as Arch, steps 4 to 7:** install an agent and sign in,
   then `fsc fetch-models`, `fscd --self-test`, `fsc setup-keys`, `fsc autostart on`
   and `fscd`. On Hyprland, Sway and niri, showing it your screen needs
   `sudo apt install grim slurp`, and dictation types with `wtype` (installed with
   FSC unless you skip recommended packages).

### NixOS and Nix

The repository is a flake, for x86_64 and aarch64 Linux.

1. **Install it in your profile:**

   ```sh
   nix profile add github:ManofJELLO/custard-fish
   ```

   This needs flakes enabled (`experimental-features = nix-command flakes` in
   `nix.conf`). Older Nix versions (such as Debian's and Ubuntu's own packages) call it
   `nix profile install`. To pin it in your own flake instead, add it as an input and
   use `packages.${system}.default`, or the overlay (`overlays.default`, which adds
   `pkgs.custard-fish`).

   **With Home Manager,** import the module and turn it on:

   ```nix
   imports = [ custard-fish.homeManagerModules.default ];
   programs.custard-fish.enable = true;
   # Start fscd with your desktop session (a systemd user service):
   programs.custard-fish.autostart = true;
   ```

   It leaves `~/.config/fsc/config.toml` to the app, which saves your choices there.
   The `autostart` service needs a desktop that starts `graphical-session.target` and
   passes `WAYLAND_DISPLAY` to systemd: GNOME, KDE and COSMIC do, and so do Hyprland,
   Sway and niri started through uwsm, `niri-session` or Home Manager's own modules for
   them.

   **To try it without installing,** `nix run github:ManofJELLO/custard-fish#fsc -- fetch-models`
   and then `nix run github:ManofJELLO/custard-fish#fscd`. Leave
   `fsc setup-keys` and `fsc autostart on` until it's installed: run through `nix run`,
   they would bind a path that Nix deletes when it cleans up.

2. **From here it's the same as Arch, steps 4 to 7:** install an agent and sign in,
   then `fsc fetch-models`, `fscd --self-test`, `fsc setup-keys` and `fscd`. If you
   use the module's `autostart`, skip `fsc autostart on`. The Hyprland file from step 6
   is in the package's `share/custard-fish/hyprland/fsc.lua` (for a profile
   install, under `~/.nix-profile`).

**On NixOS,** the popup and GPU speech recognition need the graphics drivers, which
`hardware.graphics.enable = true` turns on (desktops usually have it on already).

**With Nix on another distribution,** Nix programs can't load that distribution's
graphics drivers: the popup is drawn in software, and speech recognition falls back to
the CPU, which is slow. Start `fscd` through [nixGL](https://github.com/nix-community/nixGL),
which supplies drivers Nix programs can use. For AMD and Intel (Mesa) that's `nixGLIntel` plus
`nixVulkanIntel`, as in `nixGLIntel nixVulkanIntel fscd`; NVIDIA has its own wrappers
(`nixGLNvidia`, `nixVulkanNvidia`). Anything that starts `fscd` for you (your desktop's
autostart, or the Home Manager service) needs the same wrapper. On those distributions,
a native package (where one exists) is simpler.

Below, **Alt+A** and **Alt+Shift+A** are the keys. On a Mac, Alt is **Option**, and the
popup's **Ctrl** keys are **Cmd**.

## Getting started

**Type a question:** press **Alt+A** (or click the tray icon), type, and press
**Enter**. Press **Esc** to hide the popup again.

**Ask out loud:** hold **Alt+Shift+A**, speak, and let go. Or tap it once and just
talk: it stops listening when you stop talking.

It hears when you've finished from how you say it, not only from the pause: a question
that sounds finished is answered about half a second after you stop. If you pause to think
(*"what's the weather like, um…"*) or stop on a word that needs more (*"set a timer
for…"*), it waits, up to 3 seconds.

**See it as you say it:** tick **Live text** in the tray menu (or run `fsc live-text on`)
and what you're saying shows in the text field as you say it. It downloads a small model
(45 MB) for your language the first time: English, German, Spanish, Chinese and
Vietnamese so far. What's sent is still heard properly at the end; the live text is only
for you to watch.

**Use the wake phrase:** say *"Custard fish"*, then your question. You can say
both in one breath: *"Custard fish, how long do I boil an egg?"*

**Keep talking:** after a spoken reply it listens again, like a phone call, so you can
follow up without the wake phrase. While the status says **LISTENING**, or has
the red dot beside it, what it hears goes to the agent. Press **Esc** to hang up. It also hangs up
after a minute of silence.

**While you wait:** before it looks something up, it says what (*"Looking up trains to
Boston this evening"*), so you know at once if it misheard you. Anything it already knows
comes with that (*"It's ten past two; checking when your meeting starts"*). In longer work it
tells you when a part is done or didn't work out. The answer itself begins with what you
asked for, and the details come after. If you'd rather it kept quiet until it has the
answer, set `updates = false` under `[agent]`.

**Talk while it works:** in a conversation it goes on listening while the agent looks
something up or does a job. The status says **THINKING** or **WORKING** with the red
listening dot beside it, and changes to **LISTENING** when you speak. What you say doesn't
stop the work:

- Something new (*"what's the weather like?"*) is worked on at the same time, in a session
  of its own. The conversation shows it as **WORKING ON THIS TOO**. Each answer is told as
  soon as it's there. One that's ready while another is being spoken follows straight on, as
  if it were one answer.
- If it needs the result of what's going on (*"then mail it to Ann"*), or two others are
  being worked on already, it's **WAITING ITS TURN** and is asked after that.
- More about the same thing, begun with *"also…"*, *"actually…"* or *"I meant…"*, is added
  to what it's doing. Only Claude Code can take more while it works; with another agent it
  waits its turn.
- *"Stop"* or *"never mind"* ends all of the work, and drops what was waiting, also when you
  say it over an answer. Anything else you say over one of the answers only stops that one.

Working on several at once uses more of your agent's allowance. `parallel` under `[agent]`
says how many, besides the first; with `0` each waits for the one before it.

An answer that's ready while you're speaking waits until you've finished. Typing works the
same way, and so do the talk key and the wake phrase. Hanging up doesn't stop the work. To
turn this off, set `keep_listening = false` under `[voice]`: anything new then stops the
work, and it listens again after the reply.

It ignores voices much quieter than yours, such as a TV or someone across the room. It
knows how loud you are from the wake phrase and your first question. If it ignores you, the
popup says **IGNORING A QUIET VOICE**: speak up, or press the talk key, which makes it
listen to anyone. Someone as loud as you, or right beside you, is still heard.

**Interrupt it:** in a conversation, just start talking while it's speaking. It pauses
the moment you start; if you go on talking, it stops the reply and takes what you say as
your next question, and the agent is told where it was cut off. A nod (*"mm-hm"*,
*"yeah"*) lets it carry on from where it paused, and so do a cough, its own voice coming
back from your speakers, and (once it has [learned your voice](#recognising-your-voice))
anyone else. A short *"stop"* stops it without asking anything. To turn this off, set
`interrupt = false` under `[voice]`.

**Spoken commands:** a few short things are done by the assistant itself, straight away,
and never sent to the agent. Say them over a reply, as a follow-up in a conversation, or
after the wake phrase (*"Custard fish, louder"*):

| Say | It |
|---|---|
| *"stop"* | stops the reply, and the agent if it's still working |
| *"wait"*, *"hold on"* | holds the reply where it is; *"go on"* carries on |
| *"say that again"* | reads the last reply again |
| *"louder"*, *"quieter"* | changes how loud its voice is (saved as `volume`) |
| *"faster"*, *"slower"* | changes how fast it talks (saved as `speech_rate`) |
| *"new conversation"* | starts a new conversation |
| *"goodbye"*, *"hang up"* | ends the conversation |
| *"mute"* | mutes the wake word |

Only the whole of what you say counts: *"how do I stop a timer?"* goes to the agent. And
with nothing being said, *"go on"*, *"continue"* or *"cancel"* answers the agent, as it
would if it had just asked you something.
Each works in every language FSC speaks (*"lauter"*, *"plus fort"*, *"大声点"*), and in
English whatever the language. A single word is sometimes misheard: if so, say it again,
or press **Esc**. To turn these off, set `commands = false` under `[voice]`.

Outside a conversation, say the wake phrase while it's working or talking (*"Custard
fish, actually…"*), or press the talk key. It stops talking as soon as it hears the
phrase, and carries on if it misheard. On speakers it takes its own voice out of what the
mic hears, but a speaker much louder than you, right by the mic, can still drown you out:
turn it down or move it away. **Ctrl+C** in the popup stops a reply.

**Hear a reply:** click the speaker at the end of a reply to have just that reply read
aloud, even one you typed for. Click it again (it shows a square while reading) to stop.

**Start over:** **Ctrl+N** starts a new conversation.

**More room to read:** **EXPAND**, at the top right of the popup, makes the conversation
area about two-thirds of the screen tall; **COLLAPSE** takes it back. The popup changes
size only when you do something (open it, send a message, press one of these), never
while a reply comes in, so the text field and buttons stay where you're reaching for them.

## When it asks first

<p align="center"><img src="docs/images/popup-allow.png" alt="A permission card asking to run a command, with Allow and Deny buttons" width="680"></p>

Before the agent does something on your computer (runs a command, writes a file, opens a
web page), the reply pauses and the status turns to **ALLOW?** A card shows what it
wants to do and the exact command, address or file. You can answer in four ways:

- **ALLOW** lets it do this once.
- **ALWAYS** lets it do this kind of thing from now on without asking. It only appears
  when the agent offers it.
- **DENY** refuses. Closing the popup also counts as no.
- **By voice:** if you asked out loud, it also asks out loud (*"May I open a web page?
  Yes or no?"*). Answer *yes* or *no*. If you typed, press the talk key and say it.
  **ALWAYS** takes a click: anything within earshot,
  such as a video or a call on speaker, could say "always", so a spoken one only allows
  it this once.

Reading files, searching the web and thinking don't need your permission. Places that
hold keys, passwords and logins are the exception: SSH and GPG keys, password stores,
keyrings, browser profiles, and the sign-ins of cloud tools and of the agents themselves.
Claude can't read them at all, and when another agent's file tool reaches for them, you're
asked first.

Opening a page asks because a page can contain instructions aimed at the agent. Answer
**ALWAYS** for a site you trust, and it won't ask about that site again.

## Showing it your screen

Press **Alt+S** (Mac: **Option+S**), or run `fsc look`, and pick a part of the screen:
drag a box around it, or click a window. The popup opens with the screenshot attached to
your next question ("what does this error mean?"); type or say it. Closing the popup
drops the screenshot. **Esc** while picking cancels.

The agent can also ask to look by itself, when you say something like "what's this on my
screen?". A card asks **MAY I LOOK AT YOUR SCREEN?** first, every time, unless you answer
**ALWAYS**. The popup steps aside while the screenshot is taken.

| Desktop | How you pick |
|---|---|
| **Hyprland**, **Sway** | Drag a box, or click a window (needs `grim` and `slurp`). |
| **niri** | Drag a box (needs `grim` and `slurp`). |
| **GNOME**, **KDE Plasma**, **COSMIC** | The desktop's own screenshot tool opens; pick the area there. |
| **macOS** | Drag a box, or press Space and click a window. The first time, allow **Screen Recording** in System Settings > Privacy & Security. |

Screenshots go to the agent with your question and aren't kept: a saved conversation
shows `[screenshot]` where one was. Codex, Antigravity and OpenCode get them in the
message if they can take pictures; otherwise as a file in the assistant's workspace (the
newest 10 are kept there).

To tell the agent which window you were in, without a screenshot, set `window = true`
under `[context]`. Each question then carries the app's name and window title, and any
text you'd selected (up to 2,000 characters; not on GNOME). It's off by default.

## Dictation and reading aloud

**Dictation** types what you say into the app you're in: an email, a chat, a document,
a form. Press **Alt+Shift+D** (Mac: **Option+Shift+D**) and talk, then press it again;
or hold it while you talk and let go. It also stops after a 4-second pause. A small
marker at the bottom of the screen says **DICTATING** while it listens, and never takes
the keyboard from your app. The words are typed all at once when you finish, as one
line, and never followed by Enter, so nothing is sent before you've read it.

It's heard on your computer by the same speech model, in the language you chose, and
goes nowhere else: no agent sees it, and the log only says how many words it was. If
another window has come up by the time it's done, or your desktop doesn't let other
programs type, it's put on the clipboard instead, and the marker says **COPIED · CTRL+V
PASTES**.

| Desktop | Dictation |
|---|---|
| **Hyprland**, **Sway**, **niri** | Typed (needs `wtype`; `sudo pacman -S wtype`). |
| **GNOME**, **KDE Plasma**, **COSMIC** | Copied to paste: they don't let other programs type yet. On GNOME a notification says so, as there's no marker. |
| **Windows** | Typed, except into an app run as administrator, which Windows doesn't allow. |
| **macOS** | Typed, once you allow FSC in System Settings > Privacy & Security > **Accessibility** (it asks the first time). Until then it's copied. |

**Reading aloud:** select some text in any app and press **Alt+Shift+S** (Mac:
**Option+Shift+S**); press it again to stop. It's read in the voice FSC uses. On Linux
it reads the selection directly (not on GNOME, which doesn't allow that). On Windows and
macOS it presses Ctrl+C (Cmd+C) for you, then puts back what was on your clipboard; on a
Mac that needs the same **Accessibility** permission.

Both keys can be changed or turned off under `[keys]` in the [settings](#settings)
(`dictate`, `read`); on Linux, run `fsc setup-keys` after. `fsc dictate` and `fsc read`
do the same from a script.

## The tray icon

<p align="center"><img src="docs/images/tray-icons.png" alt="Tray icons: a white custard fish when ready, with a red dot while recording, dimmed when the wake word is muted; black on a light bar; in one colour on macOS; and the fishbone and fez alternatives" width="780"></p>

The icon is a custard fish: a taiyaki, the Japanese fish-shaped cake, torn in two with its
custard showing. It's white on a dark bar and black on a light one, with a faint outline
that keeps it in sight if your bar doesn't match your theme.

Click the icon to show or hide the popup, and right-click it for its menu (on a Mac, also
Control-click, or two fingers on the trackpad). On a Mac it's in the menu bar, in one colour
like the other icons there. A red dot means the microphone is recording. A fishbone and a fez are available
as well (see [Settings](#settings)).

The menu:

| Menu item | What it does |
|---|---|
| **Type…** / **Talk** | Opens the popup for typing, or starts listening. |
| **Mute wake word** | Stops it listening for the wake phrase, and closes the mic until you talk (on macOS the orange mic dot goes away). The talk key still works. Stays muted after a restart. |
| **Microphone** | Chooses which microphone to use. |
| **Speak replies** | Chooses when replies are read aloud: when you talk (the default), always, or never. |
| **Language** / **Voice** | Chooses the language it speaks and listens in, and the voice it uses. |
| **Speech speed** | Chooses how fast it talks, from 50% to 200%, and says a few words so you can hear it. |
| **My voice** | Learns your voice, so only you wake it and go on with a conversation, or forgets it (see [Recognising your voice](#recognising-your-voice)). |
| **Live text** | Shows what you're saying as you say it, in the text field (downloads a 45 MB model for your language the first time; English, German, Spanish, Chinese and Vietnamese). |
| **Agent** | Chooses which agent answers. Agents that aren't installed are greyed out. |
| **Model** / **Mode** | Chooses the agent's model, and how much it asks before acting. |
| **New conversation** | Starts a new conversation. |
| **Forget memories** | Deletes what it remembers about you. |
| **Style** | How the popup is drawn: original, neumorphic, neubrutalism or acrylic (see [Settings](#settings)). |
| **Colours** | Linux: takes the popup's colours from your Qt theme, your GTK theme, or its own black and white. |
| **Settings…** | Opens your settings (see [Settings](#settings)). |
| **Send performance report…** | Shows how quick FSC is on your computer, and sends that to its developer if you click **SEND** (see [Privacy](#privacy)). Up to 3 a day. |
| **Analyze PC** | Finds out again which speech models your PC is fast enough for, and uses those. It does this by itself the first time it starts; do it yourself after changing hardware or a driver, or if it chose while the PC was busy. It can't hear you meanwhile (up to half a minute on a slow PC). |
| **Restart** | Closes the assistant and starts it again, for changes to the settings file to take effect. It remembers what it would when you quit. If the file has a mistake in it, it says so and carries on instead. |
| **Quit** | Closes the assistant. |

Changes made from the menu take effect straight away and are saved.

## Keys and commands

| Key | What it does |
|---|---|
| **Alt+A** (Mac: **Option+A**) | Opens the popup for typing. |
| **Alt+Shift+A** (Mac: **Option+Shift+A**) | Hold to talk, or tap to talk until you stop. On GNOME, KDE, COSMIC and niri, tap it: their shortcuts can't act when a key is let go. |
| **Alt+S** (Mac: **Option+S**) | Pick a part of the screen to ask about (see [Showing it your screen](#showing-it-your-screen)). |
| **Alt+Shift+D** (Mac: **Option+Shift+D**) | Dictate into the app you're in: hold, or tap, talk, and tap again (see [Dictation and reading aloud](#dictation-and-reading-aloud)). |
| **Alt+Shift+S** (Mac: **Option+Shift+S**) | Read the selected text aloud; again to stop. |
| **Enter** | Sends your message. |
| **Esc** | Hides the popup, and hangs up a voice conversation. A reply still in progress finishes as text, and you get a notification. |
| **Ctrl+C** | Copies the text you highlighted in the popup. With nothing highlighted, stops the reply. |
| **Ctrl+Shift+C** | Copies the whole conversation in the popup, questions and replies, as plain text. |
| **Ctrl+N** | Starts a new conversation. |
| **Ctrl+H** | Shows saved conversations, or goes back to this one (see [Saving conversations](#saving-conversations)). |

On a Mac, use **Cmd** for the **Ctrl** keys in the popup. The global keys are set in the
`[keys]` section of the settings; on Linux, run `fsc setup-keys` after changing them. On a
Mac, Option+A normally types "å", so change them if you need that letter or another app
(such as AeroSpace) uses them.

The `fsc` command does the same from a terminal or a script. Run `fsc --help` for the
full list.

| Command | What it does |
|---|---|
| `fsc ask "…"` | Asks a question without opening the text field. |
| `fsc type` / `fsc listen` | Opens the popup for typing, or starts listening. |
| `fsc look` | Picks a part of the screen to ask about. |
| `fsc dictate` / `fsc read` | Dictates into the app you're in (run it again, or `fsc release`, to finish), or reads the selected text aloud. |
| `fsc stop` / `fsc new` | Stops the reply, or starts a new conversation. |
| `fsc allow [--always]` / `fsc deny` | Answers a permission question. |
| `fsc status` | Prints what it's doing: `ready`, `listening`, `thinking`, and so on. |
| `fsc mute [on\|off]` | Mutes or unmutes the wake phrase. |
| `fsc live-text [on\|off]` | Shows what you're saying as you say it (see **Live text** above). |
| `fsc wake [phrase]` | Shows the wake phrase, or changes it. |
| `fsc agent [name]` | Shows which agent answers, or switches to `claude`, `codex`, `antigravity` or `opencode`. |
| `fsc model [id]` / `fsc mode [id]` | Lists the agent's models or modes, or switches to one. |
| `fsc mic [name]` | Lists microphones, or switches to one (`default` for the system's). |
| `fsc speak [voice\|always\|never]` | Sets when replies are read aloud. |
| `fsc language [code]` / `fsc voice [name]` | Lists the languages or voices, or switches. |
| `fsc speed [percent]` | Shows how fast it talks, or changes it: 50 to 200, where 100 is the voice's own speed. |
| `fsc my-voice [learn\|forget]` | Says whether it knows your voice, learns it, or forgets it (see [Recognising your voice](#recognising-your-voice)). |
| `fsc memory` / `fsc forget` | Shows what it remembers, or deletes it. |
| `fsc style [name]` | Shows the popup's style, or switches to `original`, `neumorphic`, `neubrutalism` or `acrylic`. |
| `fsc position [anchor]` | macOS, Windows, and `surface = "layer"` on Linux: shows where the popup sits, or moves it to `top`, `top-left`, `center`, `bottom-right`, and so on. |
| `fsc palette [qt\|gtk\|app]` | Linux: shows where the popup's colours come from, or switches. |
| `fsc history [n] [--open]` | Lists saved conversations, or prints one; `--open` shows them in the popup. |
| `fsc settings` | Opens your settings. |
| `fsc log [--path]` | Shows the log in your file manager and prints where it is; `--path` only prints. Works when the assistant isn't running. |
| `fsc analyze` | Finds out again which speech models this PC is fast enough for (see **Analyze PC** above). |
| `fsc report` | Quit the assistant first. Tests how fast this PC hears and speaks, then saves a report with that and with how quick it was in use: the popup coming up, the wake phrase, answers. Nothing you said is in it. |
| `fsc setup-keys [--remove]` | Linux: puts the keys from `[keys]` in your desktop's shortcuts, or takes them out. |
| `fsc autostart on\|off` | Linux: starts the assistant when you log in, or stops doing that. |
| `fsc restart` | Closes the assistant and starts it again (see **Restart** above). |
| `fsc quit` | Closes the assistant. |

## Desktops

It runs on Wayland desktops. `fsc setup-keys` and `fsc autostart on` set it up on each of
these the way that desktop's own settings would:

| Desktop | Keys | Hold to talk | Popup | Tray icon |
|---|---|---|---|---|
| **GNOME** | Custom shortcuts (Settings > Keyboard) | Tap instead | A window | With the AppIndicator extension |
| **KDE Plasma** | Shortcuts (System Settings > Keyboard) | Tap instead | Window or layer | Yes |
| **COSMIC** | Custom shortcuts (Settings > Keyboard) | Tap instead | Window or layer | Yes |
| **Hyprland** | `~/.config/hypr/fsc-keys.lua` | Yes | Window or layer | With a bar that has a tray |
| **Sway** | `~/.config/sway/fsc-keys` | Yes | Window or layer | Yes (swaybar) |
| **niri** | `~/.config/niri/fsc.kdl` | Tap instead | Window or layer | With a bar that has a tray |

- **Tap instead:** these desktops' shortcuts can't do anything when a key is let go, so
  tap the talk key and just talk; it stops listening when you stop talking.
- **Popup:** a normal window by default (`surface = "window"` in the settings), or
  `surface = "layer"` for one pinned to an edge or corner of the screen. GNOME has no layer
  shell, so there it's always a window.
- **No tray icon?** The keys, the wake phrase and the app launcher's **Custard
  Fish** entry (it opens the popup when the assistant is running) all work without one.
- Both commands stop without changing anything if the keys are already taken or the
  assistant already starts at login, and tell you where.

## Choosing an agent

The agent is the AI that answers. You can switch from the tray's **Agent** menu or with
`fsc agent codex`. The current conversation ends, and the new agent starts with the same
memory of you.

| Agent | Account | Install | Sign in |
|---|---|---|---|
| **Claude** (default) | Claude Pro or Max | [Claude Code](https://claude.com/claude-code) | run `claude` once |
| **Codex** | ChatGPT | the Codex CLI and `codex-acp` (`npm i -g @openai/codex @agentclientprotocol/codex-acp`, or AUR `codex-acp`) | `codex login` |
| **Antigravity** | Google | `agy` 1.5 or newer (AUR `antigravity-cli`) | `agy acp --login` |
| **OpenCode** | none for its free models | [OpenCode](https://opencode.ai) (on Arch, `sudo pacman -S opencode`) | `opencode auth login`, only for your own providers |

On Windows, Setup installs any of these for you. By hand, Antigravity's command there is
`irm https://antigravity.google/cli/install.ps1 | iex`, and OpenCode's, with Node.js, is
`npm install -g @opencode/cli`.

If an agent isn't signed in, the popup tells you which command to run.

The tray's **Model** menu lists the agent's models. The **Mode** menu sets how much it
asks before acting. Claude's modes are Ask (the default), Accept edits, Auto and Plan.
Codex starts in read-only, which asks before any edit, command or network use. The
popup shows the current model and mode at the top.

Codex, Antigravity and OpenCode work in a folder of their own, `workspace` in the
assistant's home (see [Where things are kept](#where-things-are-kept)). They can write there freely, but they ask before
touching anything else of yours.

Any other agent that supports the [Agent Client Protocol](https://agentclientprotocol.com)
can be used too: set `backend = "acp"` and its `command` in the settings file.

## Languages and voices

It speaks and listens in English, German, French, Spanish, Italian, Portuguese, Dutch,
Polish, Swedish, Danish, Norwegian, Finnish, Czech, Russian, Ukrainian, Turkish, Hungarian,
Romanian, Chinese (Mandarin), Korean, Hindi, Vietnamese and Indonesian. At first it uses
your desktop's language, or English if that isn't on the list.

Chinese, Korean, Hindi, Vietnamese and Indonesian are new. Their spoken *yes* and *no*
were tested with synthetic voices only, and Vietnamese answers often weren't recognised
that way. If you speak one of them, a report of how it does for you would help. Japanese
and Thai aren't available yet: their voices need a different speech engine.

On Linux, install `noto-fonts-cjk` for Chinese and Korean text in the popup, and
`noto-fonts` for Hindi.

Pick another language from the tray's **Language** menu, or with `fsc language de`. It
then listens for that language, speaks it, and tells the agent to reply in it.
Permission questions are asked in it too, and *yes* and *no* are understood in that
language as well as in English. The first time you pick a language, its voice
downloads (60 to 120 MB), and it says hello when it's ready.

The tray menu, the popup and the desktop notifications switch to that language as
well. The dot-matrix status word (READY, LISTENING…) is translated where its 5×7 letters
can draw it; in Chinese, Korean, Hindi and Vietnamese it stays in English. Replies on the
command line (`fsc status` and the rest) stay in English, for scripts. The translations
are in `crates/fsc-core/ui/`, one file per language: corrections are welcome.

The **Voice** menu lists every voice available for the language, with its download size.

The wake phrase doesn't change with the language. To use one in your own language, see
below.

## The wake phrase

While the assistant is running and the wake word isn't muted, it listens for the wake
phrase. This happens entirely on your computer, and nothing is sent anywhere until it
hears the phrase. Mute it from the tray or with `fsc mute`.

To change the phrase, run `fsc wake hey computer`. It takes effect straight away. The
phrase needs at least 5 letters and at most 5 words. Longer, unusual phrases are less
likely to wake it by accident. Short everyday ones can trigger in normal conversation,
and whatever is said after a false wake goes to the agent.

It only wakes when the phrase starts what you're saying. *"Okay, custard fish"*
works, but *"we had custard fish"* doesn't. The top of the tray's right-click menu shows what
the phrase is.

The app was called Fishsticks & Custard up to version 0.31, and that was its wake phrase. It
still works: with either of the two set, both wake it.

A small, fast speech model listens for the phrase, so the popup shows **LISTENING** while
you're still talking. What you ask is then heard by the full model. If it turns out you
didn't say the phrase, the popup goes back to how it was.

The wake phrase works best with a wired or USB microphone that's always connected. Choose
one from the tray's **Microphone** menu. If that microphone is unplugged, it waits for it
to come back rather than switching to another. The tray tooltip says when it's missing.

## Recognising your voice

It can learn your voice, so that the TV or someone else in the room doesn't wake it or
carry on a conversation for you. Run `fsc my-voice learn`, or choose **My voice ▸ Learn my
voice…** in the tray, and read the passage in the popup aloud for about 20 seconds, from
where you usually talk to it. Any words in any language will do. From then on:

- Only your voice wakes it. When someone else says the phrase, the popup stays shut.
- In a conversation, it only takes follow-ups in your voice, and says **IGNORING ANOTHER
  VOICE** when it skips one.
- The talk key works for anyone. Answers under a second long, like "yes", are always
  taken: they're too short to tell.

It works best with one voice at a time: with a TV as loud as you, it may not know it's
you. The log says how like yours each voice was, from 0 to 1. Yours is usually above 0.5,
and anything under 0.3 is taken for someone else. If it ignores you, have it learn your
voice again from where you usually sit, or change `only_my_voice` in the `[voice]`
settings: `"follow-ups"` lets anyone wake it, `"off"` turns this off.

`fsc my-voice` says whether it knows your voice, and `fsc my-voice forget` (or **Forget
it** in the tray) deletes it. Telling voices apart needs a 28 MB model, downloaded the
first time you have it learn your voice: [3D-Speaker](https://github.com/modelscope/3D-Speaker)'s
CAM++, under the Apache 2.0 licence. Like speech recognition, it runs on your computer.

## Conversations and memory

A conversation lasts while you keep talking to it. After 20 minutes without a message, or
when you start a new one (**Ctrl+N**), it begins fresh. Earlier messages stay visible in
the popup above a **NEW SESSION** line.

Before a conversation ends, the agent updates a short list of lasting facts about you:
your preferences, the people and things you mention, plans you're working on, anything you
asked it to remember. It leaves out one-off questions and sensitive details. The list is
kept in `memory.md` in the assistant's home, a plain text file you can read and edit.

- `fsc memory` shows the list.
- `fsc forget` or **Forget memories** in the tray deletes it.
- To turn memory off, set `memory = false` in the `[agent]` section of the settings.

### Saving conversations

Conversations aren't kept once they've scrolled away, unless you ask for that. To save
them, set this in the settings and restart the assistant:

```toml
[history]
save = true
keep = 25        # the newest 25 are kept; older ones are deleted
```

Each conversation is then saved as a Markdown file, after every reply, with your
questions and the replies (not screenshots). To read them:

- **PAST** at the top of the popup (or **Ctrl+H**) lists them, newest first. Click one to
  read it, and **Esc** to step back. **CURRENT** returns to this conversation.
- `fsc history` lists them in a terminal, and `fsc history 3` prints the third.
  `fsc history --open` shows the list in the popup, and `fsc history --open 3` that one.
- `fsc history --path` says which folder they're in, to open them in another app.

They're kept on your computer, in `~/.local/share/fsc/conversations` (Mac:
`~/Library/Application Support/fsc/conversations`). If you've set
[`memory_path`](#sharing-memory-between-computers), they go in its `conversations` folder
instead, so your other computers can show them too. To keep them on this computer anyway,
add `local = true` under `[history]`. The agent can't read them.

### Sharing memory between computers

To have the same memory and personality on each of your computers (a Mac and a Linux
desktop, say), keep them in a folder that a sync service shares: Syncthing, Dropbox,
iCloud Drive, Google Drive, OneDrive or Nextcloud. Set `memory_path` in the `[agent]`
section of the settings on each computer to that folder, then restart the assistant:

```toml
[agent]
memory_path = "~/Sync/fsc"
# On a Mac with iCloud Drive: "~/Library/Mobile Documents/com~apple~CloudDocs/fsc"
```

`memory.md` and `persona.md` are then kept there, and [saved
conversations](#saving-conversations) if you save them. The first time a computer uses the
folder, its own memory is added to what's there, and its persona is copied in if the
folder has none yet. If two computers change the memory at once and the sync service
keeps both copies (a "conflicted copy" or `.sync-conflict` file), the assistant merges
them back into `memory.md` the next time it starts a conversation.

What each computer is allowed to do without asking (your **ALWAYS** answers) stays on that
computer. Deleting the memory with `fsc forget` deletes it on all of them. Removing
`memory_path` goes back to the files in this computer's home, as they were before.

Before you choose a folder, two things to know:
- **The sync service can read the files.** They're no longer only on your computer.
- **Whoever can change the folder can steer the assistant.** Both files become part of the
  agent's instructions, so don't use a folder that other people can write to.

## Bluetooth headsets

Bluetooth earbuds and headsets have to switch into headset mode before their microphone
works, which takes a few seconds. While that happens, the popup shows **WAITING FOR
MIC…**. During a voice conversation, replies play at headset (call) quality.

To keep music and replies at full quality, use a separate microphone (a webcam or USB
mic) for listening: choose it in the tray's **Microphone** menu.

## Privacy

- **Your voice:** speech recognition and the spoken voice both run on your computer.
  No audio is sent anywhere.
- **The wake phrase:** it listens locally and sends nothing until it hears the phrase.
- **Dictation:** heard on your computer and typed into your app; it never goes to the
  agent, and the log only says how many words it was.
- **Your voice print:** if you have it [learn your voice](#recognising-your-voice), it
  keeps a voice print in a file on your computer: 192 numbers that describe how you
  sound, not a recording. It's never sent anywhere, and `fsc my-voice forget` deletes it.
- **What is sent:** the text of your questions goes to the agent you chose, and through
  it to that company, just as if you typed it into that agent yourself. So that its
  answers suit your computer, the agent is also told your system's name, its processor
  type and your desktop (for example "Fedora Linux 41 (x86_64), GNOME desktop on
  Wayland"). The log shows exactly what it is told, on its `system:` line.
- **Your memory file:** kept on your computer, unless you choose a synced folder for it
  ([`memory_path`](#sharing-memory-between-computers)). You can read, edit or delete it.
- **Conversations:** not saved unless you turn [saving](#saving-conversations) on. Then
  they're files on your computer (or in your synced folder), and only the newest 25 by
  default.
- **Your screen:** nothing is sent unless you take a screenshot (**Alt+S**) or allow the
  agent's request to look. With `[context] window = true`, each question also carries the
  name and title of the window you were in, and the text you'd selected.
- **Performance reports:** sent only when you choose **Send performance report…** in the
  tray menu and click **SEND**. The popup first shows all of what goes: FSC's version,
  your system, processor, memory and graphics card, the speech models in use, what kind of
  microphone and speaker you have (such as USB, never their names), how long each step took
  over the last week (starting, hearing the wake phrase and you, answering, speaking), and
  how often something went wrong. Those are only numbers beside a fixed list of names, kept
  in `timings.json` on your computer until you send them. Nothing you said is in it, nor
  anything that says who you are or ties two reports together, so one can't be picked out and deleted later; all are deleted after 12 months.
  They go to a small service of ours at Cloudflare
  ([its code](server/reports/service.js)). To limit how many come in, it keeps a scrambled
  form of your internet address, which it deletes the next day (Cloudflare's own backups
  last 7 days more).
- **Speech models:** downloaded from fixed versions on Hugging Face and GitHub, and each
  file is checked against a fingerprint (SHA-256) built into the app before it's used.
- **Actions:** anything that changes your computer or opens a web page is asked about
  first, unless you've answered **ALWAYS** for it. Web searches aren't asked about.

## Settings

The tray's **Settings…** (or `fsc settings`) opens a window with the settings most people
would want to change: how it listens, its voice, the agent, how it looks, and the keys.
Most changes count at once; for the few that don't, the window says so, and has a
**Restart** button. If you have [HyprCustard](https://github.com/ManofJELLO/hyprcustard)
installed, **Settings…** opens that instead; `fsc settings --own` opens the app's own
window anyway. With one of HyprCustard's styles chosen (**Style**), the window looks as
HyprCustard's does; in acrylic it's see-through only on Linux, where the desktop can blur
what's behind it.

If you ran `fsc setup-keys` with version 0.34 or older on Hyprland, Sway, niri or COSMIC,
run it again: the window rule it wrote for the popup would also take hold of the settings
window.

All the settings are in a file, `config.toml` (see
[Where things are kept](#where-things-are-kept)). **This computer ▸ Open the file** in the
window opens it in your text editor. If it doesn't exist yet, it's created with every
setting listed and commented out. Changes to the file take effect when you restart the
assistant: **Restart** in the window or the tray menu, or `fsc restart`.

Some settings in the file you might want to change:

| Setting | What it does |
|---|---|
| `[ui] surface` | `"window"` (default) is a normal floating window. `"layer"` pins the popup to a screen edge or corner (`anchor`, `margin`, `margin_x`; also **Position** in the tray menu, or `fsc position`) and draws its own shadow, which desktops only give to windows; not on GNOME, where it stays a window. On macOS the popup always sits where `anchor` and the margins say (by default centred at the top, 120 px below the menu bar). `"headless"` shows no popup: you talk to it, and questions and typed replies arrive as notifications. |
| `[ui] tray_icon` | `"custard-fish"` (default), `"fishbone"` or `"fez"`. |
| `[ui] theme` | `"auto"` (default) picks the white or black tray icon to suit your desktop's dark or light mode (on Windows, the taskbar's). If your bar doesn't follow that, `"dark"` gives the white icon and `"light"` the black one. macOS sees to it by itself. |
| `[ui] glass`, `opacity` | macOS: the popup sits on the system's glass (Liquid Glass on macOS 26 and later), like the system's own launcher. `opacity` adds a tint over it (0, none, by default; higher is darker in dark mode, lighter in light mode). `glass = false` gives a solid panel. On Windows 11, the acrylic style sits on the system's blur, with Windows' own smaller corners; `glass = false` turns that off there. |
| `[ui] visualiser` | `"spectrum"` (default) shows bars, `"loudness"` shows a level over time. |
| `[ui] accent` | The highlight colour. By default it follows your desktop. |
| `[ui] palette` | Linux: where the popup's colours come from. `"qt"` (default) is your Qt theme, `"gtk"` your GTK theme with your own gtk.css on top, `"app"` the app's own black and white. Also under **Colours** in the tray menu, or `fsc palette`. |
| `[ui] style` | How the popup is drawn: `"original"` (default, hairline pills), or one of HyprCustard's three styles: `"neumorphic"` (soft raised and pressed-in shapes), `"neubrutalism"` (thick black outlines, hard shadows, square corners, always solid) or `"acrylic"` (frosted, the desktop blurred behind; its frost is `opacity`). Colours still come from `palette`. Also under **Style** in the tray menu, or `fsc style`. |
| `[ui] caret` | The text field's caret drawn in the style (on by default, as HyprCustard draws it): acrylic's is a bright line in a cool-to-warm glow, neubrutalism's a thick accent block with a hard shadow, neumorphic's the original style's glowing line, in your accent colour (Qt's, or the desktop's). In the original style it's the same glowing line in FSC's red on Linux, and acrylic's on a Mac, like the system's launcher. `false` gives a thin accent line. |
| `[ui] font` | The popup's font, `"0xProto Nerd Font"` by default. FSC carries that one itself, so there's nothing to install. It's also used for the icons if the font you pick has none, and in place of a font that isn't installed. |
| `[ui] width`, `max_height` | The popup's width, and how tall the conversation gets before it scrolls (until you press EXPAND). |
| `[voice] end_silence_ms` | How long a pause ends what you're saying (1.5 s). It ends sooner when you sound finished, and waits up to twice as long when you sound like you're thinking. Raise it if it cuts you off mid-thought. |
| `[voice] live_text` | Shows what you're saying as you say it, in the text field. Off by default; turning it on downloads the model for your language. |
| `[voice] smart_turn` | Hears when you've finished from how you sound and the words you end on (a small model built in). `false` goes by the pause alone. On by default. |
| `[voice] conversation` | Set it to `false` to stop listening again after each spoken reply. |
| `[voice] cancel_echo` | Takes its own voice out of what the mic hears, so you can talk over a reply on speakers. On by default. |
| `[voice] commands` | Short spoken commands ("stop", "wait", "louder", "say that again", "new conversation"; see [Getting started](#getting-started)) are done by the assistant, not sent to the agent. On by default. |
| `[voice] volume` | How loud its voice is: `1` as the voice comes. *"Louder"* and *"quieter"* change it. |
| `[voice] interrupt` | In a conversation, talking over a spoken reply stops it and takes what you say as the next question (a nod lets it go on). On by default. |
| `[voice] keep_listening` | Goes on listening while the agent works, in a conversation: what you say is added to the work or worked on beside it, and only "stop" ends it. `false` makes anything new stop the work. On by default. |
| `[voice] ignore_quieter_by` | In a conversation, how much quieter than you (in decibels, `9` by default) a voice must be to be ignored. Lower it if a TV still gets through, raise it if you're ignored, `0` turns it off. |
| `[voice] only_my_voice` | Once it has learned your voice (see [Recognising your voice](#recognising-your-voice)): `"all"` (default) means only your voice wakes it and goes on with a conversation, `"follow-ups"` lets anyone wake it, and `"off"` lets anyone do both. |
| `[voice] hang_up_after_secs` | Seconds of silence before a voice conversation hangs up. |
| `[voice] speech_rate` | How fast it talks. |
| `[voice] cpu_model` | The smaller speech model used when there's no GPU to run on, or it's a slow one: `"small-q8_0"` (default), or `""` to keep `whisper_model` (slow on the CPU, but more accurate). |
| `[voice] slow_cpu_model` | The smaller one again for a CPU that's slow with `cpu_model`: `"base-q8_0"` (default), or `""` to keep `cpu_model`. It mishears more. |
| `[voice] wake_model` | The speech model that listens for the wake phrase: `"small-q8_0"` (default) is fast. `""` uses the full model for it too, slower to notice the phrase. It's only used when it's smaller than `whisper_model`. |
| `[agent] updates` | Say what it's looking up before it does, and how longer work is going (on). |
| `[agent] parallel` | How many questions asked while it's busy are worked on at the same time (2). Each uses your agent's allowance as any other. `0`: they wait their turn. |
| `[agent] session_idle_minutes` | Minutes without a message before a new conversation starts. |
| `[context] window` | Send the window you were in (app and title) and the text you'd selected with each question. Off by default. |
| `[context] screen_tool` | The agent's request to look at your screen: `"ask"` (default) asks each time, `"always"` doesn't, `"off"` takes the tool away. |

The settings file lists them all, with explanations (on Linux it's also at
`/usr/share/custard-fish/config.example.toml`).

**Colours and style:** on Linux the popup follows your Qt theme's colours (qt6ct on
Hyprland, as HyprCustard sets them) and your desktop's light or dark mode. Choose
**Colours ▸ GTK theme** in the tray menu to follow your GTK theme instead, or **App's
own** for plain black and white. On a Mac it sits on the system's glass and follows its
light or dark mode. **Style** in the tray menu draws it in one of
[HyprCustard](https://github.com/ManofJELLO/hyprcustard)'s styles, in those same colours:

<p align="center"><img src="docs/images/popup-styles.png" alt="The popup in its four styles: original, with a red glowing caret; neumorphic, with soft raised and pressed-in shapes; neubrutalism, with thick black outlines and hard shadows; and acrylic, frosted, with the desktop blurred behind it" width="780"></p>

Acrylic shows the desktop through the popup, blurred where your compositor blurs it. On
Hyprland, the layer rule in `fsc.lua` turns blur on for the layer popup. If you write your
own rule, keep its `ignore_alpha` below the panel's real opacity: acrylic draws the panel
at `opacity` (from 0.3 to 0.95), or at 0.66 if you haven't set one. Above that, the
compositor skips the blur. HyprCustard's FSC page warns about this and can lower it for you.

**Personality:** how the assistant talks is described in `persona.md` in the assistant's
home (or the [`memory_path`](#sharing-memory-between-computers) folder). Edit it and press **Ctrl+N** to start a conversation with the change. Leave out
which system you're on: the app adds that itself each time.

**What Claude may do without asking:** your **ALWAYS** answers are saved in
`.claude/settings.local.json` in the assistant's home. Remove an entry from its `allow`
list to be asked again, or add one to `deny` to refuse it every time.

### Where things are kept

| | Linux | macOS | Windows |
|---|---|---|---|
| Settings | `~/.config/fsc/config.toml` | `~/Library/Application Support/fsc/config.toml` | `%APPDATA%\fsc\config.toml` |
| The assistant's home (memory, persona, workspace) | `~/.local/share/fsc/home` | `~/Library/Application Support/fsc/home` | `%APPDATA%\fsc\home` |
| Saved conversations, if you save them | `~/.local/share/fsc/conversations` | `~/Library/Application Support/fsc/conversations` | `%APPDATA%\fsc\conversations` |
| Memory, persona and saved conversations, if you set `memory_path` | that folder | that folder | that folder |
| Your voice print, if it learned your voice | `~/.local/share/fsc/my-voice.json` | `~/Library/Application Support/fsc/my-voice.json` | `%APPDATA%\fsc\my-voice.json` |
| Speech models | `~/.local/share/fsc/models` | `~/Library/Application Support/fsc/models` | `%LOCALAPPDATA%\fsc\models` |
| Log | `~/.local/state/fsc/fscd.log` | `~/Library/Application Support/fsc/state/fscd.log` | `%LOCALAPPDATA%\fsc\state\fscd.log` |

## Troubleshooting

- **No reply, or an error about signing in:** run the agent's sign-in command (see
  [Choosing an agent](#choosing-an-agent)). The popup names the command.
- **It doesn't hear you:** check the tray's **Microphone** menu, and that **Mute wake
  word** isn't ticked. Run `fscd --self-test` to check the speech models.
- **Answers take long:** it should say what it's looking up before a lookup, or if the
  agent leaves that out, "Let me check" after 4 seconds. The log has a line for each answer that says where the time
  went, such as `answered after 17.4s: Claude 5.1s, its tools 12.0s, fsc 0.3s`. "Its
  tools" is mostly waiting for websites.
- **It cuts you off mid-sentence:** raise `end_silence_ms` in the `[voice]` settings. If
  it answers before you've finished when you stop only briefly, set `smart_turn = false`.
  In `fsc log`, *sounded finished* lines show when it ended early, and how sure it was.
- **It doesn't hear the wake phrase while it's talking:** turn the speaker down or move it
  away from the mic. In `fsc log`, the *finished speaking* lines say how loud its own voice
  was in the mic, and how much was left once that was taken out.
- **It answers the TV, or ignores you, in a conversation:** have it
  [learn your voice](#recognising-your-voice), or change `ignore_quieter_by` in the
  `[voice]` settings. The log says how much quieter than you each ignored voice was, and
  how like yours.
- **Dictation is copied instead of typed:** the log's *dictation copied* line says why:
  `wtype` isn't installed, another window came up, or (on a Mac) FSC isn't allowed under
  Accessibility.
- **It wakes up by accident:** have it [learn your voice](#recognising-your-voice), or
  choose a longer or more unusual phrase with `fsc wake`.
- **It ignores you after learning your voice:** have it learn your voice again
  (`fsc my-voice learn`) where you usually sit, with nothing else playing. The log's
  *like theirs* lines show how close your voice came; send them with a report.
- **The acrylic popup isn't blurred:** on Windows, the blur needs Windows 11 (version 22H2
  or later). On Linux, your compositor's blur rule skips it. Lower the
  rule's `ignore_alpha` below the panel's opacity (see
  [Colours and style](#settings)), or use the rule in `fsc.lua`.
- **Nothing happens when you press Alt+A:** check that the assistant is running
  (`fsc status`), and run `fsc setup-keys` again: it says if another shortcut has the key.
  On a Mac, check that no other app uses Option+A, or choose other keys in `[keys]`.
- **The log says "OpenGL isn't working here":** the popup still works, drawn in software,
  but your graphics driver isn't loading. Speech recognition is then usually on the CPU
  too (the log says which). Check that your distribution's Mesa or NVIDIA OpenGL and
  Vulkan packages are installed; with Nix on a distribution other than NixOS, see
  [NixOS and Nix](#nixos-and-nix).
- **On a Mac, it can't find your agent:** it looks where your shell does (your login
  shell's PATH). Check that `claude` (or your agent) runs in a new Terminal window.
- **To see what it's doing:** read its log, `fscd.log` (see
  [Where things are kept](#where-things-are-kept)). `fsc log` opens its folder for you;
  on Windows, where File Explorer hides `AppData`, that's `.\fsc.exe log`, or press
  Win+R and enter `%LOCALAPPDATA%\fsc\state`. The log from the run before is kept as
  `fscd.log.old`, which is the one to look at after a crash or freeze.
- **If it feels slow:** the log times each wait. `popup on screen after` counts from the
  key, tray click, command or wake phrase to the popup being drawn; `wake phrase spotted`
  says how far into what you said it knew the phrase; `mic live after`, `transcribed …
  in` and `answered after` cover listening, hearing and the answer. `fsc report` adds
  them up: how often, the middle time and the longest.
- **Reporting a problem:** [open an issue](https://github.com/ManofJELLO/custard-fish/issues/new/choose)
  and attach the log. It doesn't hold the conversation, but it does note what it heard
  around the wake phrase, so look it over before you post it.

## Updating and uninstalling

**If you have it as Fishsticks & Custard** (its name up to version 0.31): update as you
always do. Your settings, memory, conversations and keys stay, and so do the `fsc` and
`fscd` commands. `pacman` asks whether to replace the old package: say yes. On macOS, if you
had it open at login, add it again in System Settings › General › Login Items. On Windows,
the Start menu shows the old name until you run the new installer once; updating from the
tray doesn't change it. The addresses you set up for `pacman`, `apt`, Homebrew, Scoop or Nix
go on working under the old name.

**macOS:** update with `brew update && brew upgrade --cask custard-fish`, then
quit it from the menu and open it again. To uninstall, run
`brew uninstall --cask custard-fish`; add `--zap` to remove your settings,
memory, models and log as well.

**Arch Linux:** updates arrive with your normal `sudo pacman -Syu`. Afterwards, restart
the assistant: **Restart** in its tray menu, or `fsc restart` (0.33 and earlier can't do
that: `fsc quit`, then `fscd`). To uninstall, first run
`fsc setup-keys --remove` and `fsc autostart off`, then
`sudo pacman -Rns custard-fish`. Your settings and data stay in
`~/.config/fsc` and `~/.local/share/fsc`. Delete those folders to remove them too.

**Windows:** choose **Update to …** in the tray menu when it appears, or run
`.\fsc.exe update`. It downloads the new version, quits, swaps the files in its folder and
starts again; `%LOCALAPPDATA%\fsc\state\update.log` says how that went. (Versions before
0.16.5 can't do this: quit it from the tray icon, replace the folder with the new zip's,
and open `fscd.exe` again.) With Scoop, quit it from the tray icon and run
`scoop update custard-fish`. To uninstall, remove it in Settings › Apps ›
Installed apps, which also offers to remove your settings, memory and models. Without the
installer, quit it, delete the folder (or `scoop uninstall custard-fish`) and its
shortcut in `shell:startup`, if you made one, then `%APPDATA%\fsc` and `%LOCALAPPDATA%\fsc`
to remove your settings, memory, models and log as well.

**Debian and Ubuntu:** updates arrive with your normal `sudo apt update && sudo apt upgrade`.
Afterwards, restart it as on Arch. To uninstall, first run
`fsc setup-keys --remove` and `fsc autostart off`, then
`sudo apt remove custard-fish`, and delete
`/etc/apt/sources.list.d/custard-fish.sources` and
`/etc/apt/keyrings/custard-fish.asc` to drop the repository. Your settings and
data stay in `~/.config/fsc` and `~/.local/share/fsc`, as on Arch.

**Nix:** update with `nix profile upgrade custard-fish` (or update your flake
input), then restart it the same way. To uninstall, run `fsc setup-keys --remove` and
`fsc autostart off`, then `nix profile remove custard-fish` (or turn the
module off).

If the update notes ask for new speech models, run `fsc fetch-models`. Version 0.10.0
adds a small model for the wake phrase (about 250 MB); until you fetch it, the wake phrase
is heard by the full model, more slowly.

Version 0.11.0 adds `fsc setup-keys` and `fsc autostart on`. If you pasted the Hyprland
lines from an earlier version, they keep working (with Super+A). To use the commands
instead, take those lines out of your config first: both commands stop if they find them.

Version 0.12.0 adds **Alt+S** to show it part of your screen. If you set up your keys
with `fsc setup-keys`, run it again to add the new key. On Hyprland, Sway and niri it
needs `grim` and `slurp` (`sudo pacman -S grim slurp`, or `sudo apt install grim slurp`).

Version 0.23.0 adds dictation (**Alt+Shift+D**) and reading aloud (**Alt+Shift+S**). If
you set up your keys with `fsc setup-keys`, run it again to add them. On Hyprland, Sway
and niri, typing needs `wtype` (`sudo pacman -S wtype wl-clipboard`; the Debian and
Ubuntu packages bring it with them).

---

## Licence

Custard Fish is free software under the
[GNU Affero General Public License, version 3 only](LICENSE): use it, change it and
share it, at home or at work. What you share, or offer to others over a network, stays
under the same licence, with its source. A [commercial licence](COMMERCIAL.md) is
planned for those who can't do that. Versions 0.23.0 and earlier were released under the
MIT licence, and stay under it. To contribute, see [CONTRIBUTING.md](CONTRIBUTING.md).

It's built on eSpeak NG, whisper.cpp, ONNX Runtime, Qt and more, and downloads speech
models and voices with licences of their own. [THIRD-PARTY.md](THIRD-PARTY.md) lists
them. Some voices are for non-commercial use only: for use in a business, it says which
to pick. The popup's font is [0xProto](https://github.com/0xType/0xProto) with the icons
of [Nerd Fonts](https://www.nerdfonts.com), under the
[SIL Open Font License](crates/fsc-app/fonts/OFL.txt).

To build from source, run `cd packaging/arch && makepkg -si`. For working on the code, see
[docs/DEVELOPING.md](docs/DEVELOPING.md).
