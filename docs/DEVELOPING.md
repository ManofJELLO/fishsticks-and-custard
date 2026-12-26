# Developing Custard Fish

Notes for working on the code. Using the assistant is covered in the [README](../README.md).

## Layout

```
crates/fsc-core   IPC protocol and transport, config, paths, model registry, agent sessions: Claude stream-json, ACP
crates/fsc-audio  mic/speaker (cpal), Silero VAD + Piper or Supertonic (ONNX Runtime), whisper.cpp STT, spectrum.
                  The engine (lib.rs) runs on its own thread; detector.rs hears the wake phrase,
                  listening.rs an utterance, barge.rs talking over a reply, speaking.rs replies,
                  learning.rs the user's voice, live_text.rs live text; later.rs carries every
                  answer from a background thread (see "Slow PCs in tests" below)
crates/fsc-app    `fscd`: controller (the popup's logic, no toolkit), Qt Quick popup via cxx-qt
                  (window or layer-shell), tiny-skia drawing, ksni tray, portal theme/accent watcher,
                  socket server
crates/fsc-cli    `fsc`: control CLI for desktop shortcuts and scripts; `fsc setup-keys` and `fsc autostart` (setup_keys.rs) write desktop configs
voice-home/       defaults seeded into ~/.local/share/fsc/home (persona + tool allow-list)
packaging/        Hyprland snippet, example config, Arch PKGBUILD + signing key, release check
.github/workflows CI: build, sign and publish the pacman repository
```

## How it fits together

- **Claude** runs through Claude Code's stream-json mode (`claude -p`), with
  `--permission-prompt-tool stdio` so permission questions come to the popup. Its
  allow-list lives in the assistant home's `.claude/settings.local.json`, because
  Claude Code ignores a folder's shared `settings.json` allow-list until the folder has
  been trusted interactively.
- **Codex, Antigravity, OpenCode and other ACP agents** speak the Agent Client Protocol.
  Each session gets the persona as a system prompt. Conversations rotate to fresh
  sessions in the same agent process.
- **The popup** is split in two. `controller.rs` holds all of its logic and state, with
  no toolkit: commands, agent and audio events, the conversation as data
  (`history.rs`), and a list of effects for the view (show, hide, flash, copy,
  scroll). `qt/bridge.rs` is the only Qt code in Rust: the `Backend` singleton QML
  talks to, and `Raster`, which shows the parts drawn in Rust with tiny-skia (panel,
  dot-matrix status, visualiser; `draw/`). The QML in `crates/fsc-app/qml` is the
  view. Layer mode uses layer-shell-qt's QML module (`LayerPopup.qml`), so nothing
  links against it. Where the compositor has no `zwlr_layer_shell_v1` (GNOME),
  `fsc::has_layer_shell()` in `cpp/fsc_qt.h` says so at start and fscd uses the window.
  Compositors give layers no shadow, so `Shadow.qml` draws HyprCustard's: the window is
  bigger than the panel by `panel::ROOM` all round, the margins are less by as much, and
  the room lets clicks through. `cpp/blur.cpp` has the compositor blur behind the panel
  only (ext-background-effect-v1), as a layer rule would blur behind the shadow too; it
  needs Qt's private headers (Debian: `qt6-base-private-dev`), and is left out without.
- **The font** (`crates/fsc-app/fonts`, from Nerd Fonts v3.5.1) is built into fscd and
  loaded where the system doesn't have it. Use its icons in the popup, not other symbols
  such as ✓ or ⏎, which depend on what else is installed.
- **Platforms:** the IPC transport (`fsc_core::ipc`: Unix socket, or a named pipe on
  Windows), paths, the mic list (`pw-dump` on Linux, cpal elsewhere) and desktop calls
  (`fsc-app/src/platform.rs`) are the platform-specific parts. The tray and the
  portal watcher are Linux-only for now (`tray_none.rs` elsewhere).
- **Wake phrase:** Silero VAD cuts speech into segments. Each segment is transcribed by
  whisper on the GPU (~0.25 s), and a fuzzy match checks whether it starts with the
  phrase. Long segments are checked after 2.5 s and dropped early if they don't start
  with it. A trained openWakeWord model could be added later as a cheaper first stage.
- **Whose voice it is:** in a conversation, `fsc-audio/src/near.rs` ignores speech much
  quieter than the user's. Its numbers were set on three meetings of the AMI corpus (real
  talk, each person on a mic of their own and all on one on the table). At the default 9 dB
  everyone was heard at their usual level on the table mic, 94% of the time 6 dB quieter
  (about twice as far away), and no remark was cut short. Of 30 s of constant talk 12 dB
  quieter, 0.2 recordings were sent on; 15 dB quieter, none. On mics worn by each person the
  figures are less good (93% heard, 0.4 and 0.2 sent on). A TV about as loud as the user
  gets through.
- **Waiting less:** what was said is transcribed as soon as there's a 0.4 s pause (0.8 s
  where whisper is slow), while the rest of `end_silence_ms` shows whether that was all. If
  the user carries on, the run is dropped (`Wanted` in `stt.rs`); whisper.cpp only looks at
  that between its encoder and decoder.
- **When they've finished** (`turn.rs`, `fsc_core::turn_words`): Pipecat's Smart Turn v3.2,
  built in (8.7 MB, `crates/fsc-audio/models`), hears it in the voice, on the last 8 s,
  0.25 s into a pause. If it's sure (over 0.5), the pause is transcribed at once, and what
  was said is done when the words don't end on one that needs more (`turn_words::ending`:
  "the", "and", a thinking sound, a trailing comma). Otherwise it's asked again at 2/3 of
  `end_silence_ms`, and if it's still not sure and the words agree, it waits up to twice
  `end_silence_ms`. Used after the
  wake phrase and while listening; not for dictation. Measured on Piper questions through
  the wake detector (`turn_ends_when_they_sound_done`): done 0.65 s after the voice rather
  than 1.53 s. Synthetic voices fool the model, though: Piper lets its pitch fall on the
  last word of a half sentence, and "how do I change the," scored 0.97 in all six voices
  tried; trailing "um" or "and" scored 0.01. Hence the words. On AMI meetings (real talk,
  where nearly every pause is followed by a full stop in the transcript, so a rough label)
  the model alone ended 48% of finished sentences early and cut into 25% of pauses
  mid-thought. The whole rule, with the transcripts' last words for whisper's, ended 52% of
  finished sentences early and made 4% wait the longer pause; it cut off 46% of the
  mid-thought pauses (24 of them), against 42% by the pause alone. Letting the model alone
  (under 0.1) choose the longer wait cut off 38%, but made 30% of finished sentences wait.
  Untried on the user's own voice. The features match Hugging Face's
  `WhisperFeatureExtractor` (`features_match_whisper`).
- **Live text** (`live.rs`, `[voice] live_text`, off by default): Moonshine's tiny
  streaming models (MIT; `fsc_core::models::LIVE_LANGUAGES`, the five of FSC's languages
  it has them for; its Korean and Ukrainian are non-commercial only). Downloaded from
  download.moonshine.ai's dated folder `MOONSHINE_REV`, checksums by `model_hashes.py`,
  into `models/moonshine/tiny-streaming-<code>`. The C++ in Moonshine's repo
  (`core/moonshine-streaming-model.cpp`) was ported, not linked: frontend (80 ms chunks,
  its weights from `frontend.weights.ort` as extra inputs), encoder over a window with 96
  frames of left context and 16 of lookahead, adapter, `cross_kv`, then the decoder from
  the start each time, greedy. The 2026-11-07 models' encoders take a cache; given an empty
  one they match the older encoder exactly (checked on English), so the window is fed again
  as the published code does. A run per utterance on a thread (`LiveRun`), text again after
  each 0.4 s of audio: 0.4 s of work for 3.6 s of speech, one thread. While listening, and
  after the wake phrase (cut out of the text by `after_phrase`: the tiny model mishears it).
  Whisper still makes what's sent. `--ignored live_text_as_it_comes` (with
  `FSC_LIVE_MODEL` and `FSC_LIVE_WAV`) matches what a Python port heard, update for
  update.
- **A TV or a call in the background:** speech that goes on and on is checked for the wake
  phrase every 2 s. On the CPU that's a glance first (`Stt::glance`: a shorter window, no
  retries), and the usual check only if the glance is `wake::nearly` the phrase or stopped
  after a word or two. Judge changes to it by a few hundred calls over real talk: single
  ones come and go.
- **Starting:** what hearing the wake phrase takes loads first, and the reply voice after it
  in the background (`Engine::load`). What's to be said before it's in waits (`unsaid`).
- **Slow PCs:** how fast speech recognition is on this PC, and so which models it uses, is
  kept in `speech-speeds.json` beside the log (`fsc-audio/src/speeds.rs`). It's timed at the
  first start, with other models or hardware, and by **Analyze PC** (`Stt::analyze`); on the
  CPU the smallest model goes first, and where that's slow the bigger one isn't tried. Other
  starts go by what's kept, those after an update too: a minute into a version's first run
  `Stt::check` times the models in use again, gives way to anything there is to hear, and
  if things have changed forgets them, for the next start to find out. A GPU has to be slow
  at two starts, hours apart: the first time it may only be busy.
- **Drawing:** the popup draws frames only while `Backend.moving`: from anything happening
  (`with_ctl`) until the visualiser is still. Something new that moves by itself must count
  in `Controller::still`.
- **Talking over a reply:** `fsc-audio/src/echo.rs` takes the reply out of what the mic
  hears (WebRTC's AEC3, from the `sonora` crate) before the wake phrase is looked for, and
  the reply is paused once it's spotted. Without the pause, what's left of the echo hides
  the end of what the user says. The canceller is set to leave more echo than a call could:
  its usual settings also remove the user while both talk.

## Build

```sh
sudo pacman -S --needed clang vulkan-headers espeak-ng qt6-base qt6-declarative qt6-wayland layer-shell-qt
cargo fetch --locked && packaging/fix-shaders.sh
cargo build --release
```

Without `fix-shaders.sh`, linking fails on missing `set_rows_*_rte` symbols where `glslc` is
2026.5 or newer, as on Arch.

The first build compiles whisper.cpp and its Vulkan shaders. On a machine that
dislikes sustained all-core load, limit it: `CMAKE_BUILD_PARALLEL_LEVEL=4 cargo build -j 4`.

CI (`ci.yml`) runs every crate's tests on Linux (Debian 13), macOS and Windows, and
clippy (`-D warnings`) on Linux. It also runs `cargo deny check` (`deny.toml`): known
security advisories, unmaintained direct dependencies, yanked crates, and licences that
must suit both AGPL-3.0 and a later paid licence. espeak-ng is GPL-3, and espeak-rs-sys
declares only MIT, so `deny.toml` names it as GPL-3 itself. A new advisory can fail CI
with nothing changed here: update the crate, or replace it as chrono was (with jiff).

Previews without running the app:
- `fscd --dump-icons DIR` writes every tray icon variant as a PNG.
- `FSC_QML_TESTS=1 cargo test -p fsc-app qml` runs the popup's and tray's own QML with a
  stand-in for the Rust side (`crates/fsc-app/qml-tests/`), without a window. It needs
  Qt's `qmltestrunner` and QML modules, so without the variable it's skipped; CI sets it
  on Linux.
- `FSC_VIZ_PNG=DIR cargo test -p fsc-app preview -- --ignored` renders the visualiser
  and the layer-mode panel.
- `FSC_SHOT=FILE.png` saves the popup to that PNG every second while it's up. With
  `QT_QPA_PLATFORM=offscreen QT_QUICK_BACKEND=software` it runs with no window on
  screen at all, so the look can be checked without taking focus (layer mode needs a
  real Wayland session; offscreen shows the window version). For a particular screen
  size, use `QT_QPA_PLATFORM=offscreen:configfile=screen.json` with
  `{"screens":[{"name":"S1","x":0,"y":0,"width":2560,"height":1440,"logicalDpi":96,"logicalBaseDpi":96,"dpr":1}]}`.

## Slow PCs in tests

Whether a decision comes out right can depend on how fast this computer is: a pause
after "um" was cut short only when the machine was busy. Every answer from a background
thread (each transcription, the end-of-turn model, loading the live-text model, the check
on talk over a reply) comes through `later::Later`, and a test can set its pace for its
own thread: `later::pace(Some(|name| …))` does the work at once and shows each answer only
after so many looks (one a 32 ms chunk), by the thread's name ("fsc-turn", "fsc-stt",
"fsc-wake-stt", "fsc-barge", "fsc-live-load"). So a slow PC is played exactly, every time.
`turn_ends` does that for the end of a turn: whisper 1 s and 2 s late with the turn model
quick, and everything 1 s late. `FSC_TRACE_TURN=1` prints what each pause was decided on.

`FSC_TEST_PACED=1` paces the voice tests the same way, as on a quick PC, and takes out
the rest of what changes from run to run: Piper's voices leave out their random noise,
whisper counts every run as 0.32 s, and a small model on the CPU goes through the least
of its window. The same test then hears the same words every time, on any machine. The
`voice` workflow (`.github/workflows/voice.yml`) runs them that way on CI's CPU with
`small-q8_0`, the model a PC without a fast GPU gets, and the CPU code a release ships
(`FSC_CPU_CODE`, built by `packaging/cpu-code/build.sh`), for changes to how FSC hears and
once a week; `fetch_voice_test_models` downloads what they need. Locally:

```sh
FSC_TEST_MODEL=small-q8_0 FSC_TEST_PACED=1 cargo test -p fsc-audio --release -- \
  --ignored --test-threads 1 fetch_voice_test_models turn_ends only_my_voice_wakes_it
```

`FSC_TEST_VOICE` gives `wake_detector_end_to_end` another voice than the configured one.
Two probes measure what whisper's English prompt does, with others to compare
(`FSC_PROBE_PROMPTS`, `|` between, `{usual}` for the usual one): `probe_trailing_fillers`
(whether a trailing "um" is written, and the end-of-turn model's answer) and
`probe_prompt_words` (words wrong in plain requests, and how many sound unfinished).

## Measuring on another computer

`fsc report` times hearing and speaking on the computer it runs on, says a reply of half
a minute through the speakers with the code a real one goes through, and counts the
pauses: the speaker waiting for the voice, and holes where the sound device ran out. It
saves that as `report-<date>.txt` beside the log, with the timings from the last real use,
and opens the folder. Quit fscd first. Speed is only worth measuring with a release's own
files (or CI's, kept 14 days with each run): a build from source is made for the PC it was
built on, and is several times faster at whisper without a GPU.

`UPDATES` in `fsc-core/src/agent/mod.rs` tells every agent to say what it's looking up,
right before the tool (`[agent] updates`), and `ANSWERING` to begin with the answer. The app flushes the sentence when the
tool starts (`AgentEvent::ToolUse`). To see how well an agent keeps to it, and when each
sentence comes, run `cargo test -p fsc-core real_claude_speaks -- --ignored --nocapture`
with `FSC_MODEL`, `FSC_BACKEND`, `FSC_UPDATES=0` and `FSC_ASK` (your own questions, a line each).

The "answered after" lines among those timings split the wait for each answer between the
agent, its tools, your permission and fscd (`fsc-app/src/wait.rs`). The log also names the
kinds of tool; the report leaves them out.

The tray's **Send performance report…** is something else: what kind of PC it is, and how
long each step took over the last week. fscd counts those as it goes
(`fsc-core/src/timings.rs`): a fixed list of steps and problems with numbers beside them,
which has no way to take any text. `fsc-core/src/perf.rs` makes the report of it, and
`fsc-app/src/controller/reports.rs` shows it in the popup and sends it on a click.

To time another step, add it to `Step`, call `took` where it happens, and add its name to
`STEPS` in `server/reports/service.js` and to `example.json` (both sides' tests read that).
The service, a Cloudflare Worker with a D1 database, refuses any name or field it doesn't
know, so deploy it before releasing the app:

```sh
node --test server/reports/test.mjs     # nothing online; needs Node 22.13 or newer
node server/reports/read.mjs            # what's been sent, by type of PC, slowest steps first
cd server/reports
npx wrangler dev --local                # try it: FSC_REPORT_URL=http://127.0.0.1:8787/v1/report fscd
npx wrangler deploy                     # needs `npx wrangler login`
```

A new database needs `npx wrangler d1 create fsc-reports`, then `d1 execute fsc-reports
--file schema.sql`, with `--local` for trying it and `--remote` for the real one.

`fsc report`'s code is `crates/fsc-audio/src/report.rs` (`fscd --report`) and
`crates/fsc-cli/src/report.rs`. `cargo test -p fsc-audio --release -- --ignored reply_`
checks the same reply against a pretend speaker.

## Supertonic's voices

Supertonic 3 (`fsc-audio/src/supertonic.rs`) is a second kind of voice, for a build without
eSpeak NG (see COMMERCIAL.md): it reads letters rather than phonemes. Its ten voices speak
all of FSC's languages but Norwegian and Chinese, from one download of 400 MB. They're
named "en-F1-supertonic", so the language still comes first, and `config::voice_for` keeps
the voice when the language changes. Supertone stopped working on it in September 2026. The
files come from their archive; the code that runs them is FSC's own, and there's no way to
train it further, as neither the means nor the recordings were released.

Measured 2026-12-26 on a Ryzen 7 5800XT, beside Alan (Piper):

| | Supertonic | Alan |
|---|---|---|
| Speech made, against the time it takes to say | about 5 times as fast | 39 times |
| Memory | 470 MB | 130 MB |

- **Steps:** 8, or 5 on a PC that makes speech less than 3 times as fast as it's said
  (`KEEPS_UP`). Whisper heard 1.5% of the letters wrong with 8, 1.6% with 5 and 38% with 3.
- **Threads:** 2. More are no quicker.
- **Ends:** it leaves about half a second of quiet on both sides of everything it says;
  `trimmed` takes that off. It's also about 8 dB quieter than Alan, which `louder` makes up.
- **Numbers:** two of the ten voices said "$1,250.99" as "1,050.99". `numbers.rs` writes
  amounts, decimals and versions out in English; other languages still go as they are, and
  Hindi's numbers and Hungarian's times come out badly.

`cargo test -p fsc-audio --release -- --ignored --nocapture supertonic_round_trip` says
FSC's own phrases in all 21 languages and has whisper hear them back. The settings above it
in `tests.rs` pick languages and voices, take your own lines, and keep the sound.

## Recognising the user's voice

`crates/fsc-audio/src/speaker.rs`: 3D-Speaker's CAM++ (zh-en "advanced", 192 numbers,
Apache 2.0) through ONNX Runtime, fed Kaldi filterbank features computed in Rust as
sherpa-onnx computes them. A voice counts as the user's when its print's cosine with
theirs is 0.3 or more (`SAME`). Measured 2026-12-20 on LibriSpeech test-clean (40 voices)
and three AMI meetings, at 0.3: the user is never refused in quiet, 2% of the time over a
TV 10 dB quieter (1.5 s) or 5 dB quieter (3 s); about 3% of other voices' clips get
through. It was the fastest of five models tried (30 ms for 3 s on one core) and the best
over a TV and in a real room. Prints use only the speech in a recording (`speech_only`):
silence makes all voices look alike.

- `FSC_SV_REF=DIR cargo test -p fsc-audio --release -- --ignored sherpa` checks the
  prints against sherpa-onnx's own (`DIR/ref.json` with the clips as raw f32, made by its
  Python package).
- `cargo test -p fsc-audio --release -- --ignored only_my_voice` learns one Piper voice
  from a passage and checks that only it wakes the wake detector, over talk too.
- The log's *like theirs* lines give every score: ask for them if it ignores someone, or
  lets the TV through.

## Talking over a reply

In a conversation, `Barge` (fsc-audio) watches the held mic while a reply plays, on the
same echo-cancelled audio and VAD as the wake phrase (`WakeDetector::tap`). A voice
onset pauses the player at once, if it starts at least `BARGE_ABOVE_FLOOR` (10 dB) above
the floor (the mean of what's left of our own voice over about 2 s) and isn't much
quieter than the user. Then, from how long they talk (`BARGE_GOING_ON`, 1.2 s), the
transcript (nods, stop words, at least 3 words for a short remark, our own words coming
back) and the voice print, it either resumes or stops the reply and hands the mic to a
follow-up `Listening` that starts with what was said (`AudioEvent::Interrupted`).

Measured in the virtual-mic rig with FSC's speech played through a room impulse response
into the fake mic (as in the echo rig): onsets from the echo were up to 8 dB above the
floor, the user's 13 to 18 dB, in a room where the speaker is as loud as the user and
one 6 dB louder. `short_words_over_speech` (ignored; needs Piper voices) checks that no
nod is read as a stop. Set `FSC_TRACE_BARGE=1` to log each onset's level above the floor.

## Spoken commands

`fsc_core::commands` holds a fixed list of phrases per language (and English's, heard in
every language). `heard` matches only the whole utterance, after taking fillers and
polite words off either end, so a question that mentions "stop" isn't one. The engine
checks what's said over a reply (`step_barge`, before the nod rules) and emits
`AudioEvent::Command`; the controller checks follow-up transcripts and what follows the
wake phrase. "Wait" holds the reply (`Engine::held_since`, not resumed by the wake
phrase's 2 s timeout) until "go on" or `HELD_MAX`.

What's said over a reply is heard with `Listen::Over`, a prompt listing the commands and
nods (English only; other languages' prompts get read into short answers). In
`commands_over_speech` (ignored; four Piper voices, 68 cases) it heard 66 right against 62
with the usual prompt, and turned no nod or noise into a command, though noise comes out
as "Yeah." with it: so it isn't used while a permission question is open.
`phrases_are_unambiguous` checks every language has phrases and none means two things.

## Releasing

First run `packaging/release/check.py`. It checks whether anything the app depends on has
changed since the last release was tested:
- **Agents** (claude, codex-acp, codex, agy, opencode): checks the installed version against
  the one recorded in `packaging/release/tested.json` and against the newest upstream. If an
  agent's version changed, its real end-to-end tests run again (`--live` reruns them all).
- **Packages:** checks that every PKGBUILD package still exists.
- **Crates:** shows available Rust crate updates.
- **Models:** checks that the default speech models still download, and whether they
  changed upstream.
- **CI:** checks the GitHub Actions versions.
- **Build:** runs `cargo test` and clippy.

Speech-model downloads are pinned to upstream revisions, with a SHA-256 for every file,
in `crates/fsc-core/src/model_hashes.rs`. It's generated by
`packaging/release/model_hashes.py`. Rerun that script when check.py notes a newer
revision you want, or after changing `voices.rs` (`--keep` stays on the same
revisions). Then test speech again.

Fix anything marked FAIL and read the WARNs. Then rerun with `--record` to save what was
tested, and commit `tested.json` with the release.

Bump `version` in `Cargo.toml` and `pkgver` in `packaging/arch/PKGBUILD` (they must match),
run `cargo update -w`, regenerate `packaging/arch/.SRCINFO` (`makepkg --printsrcinfo`),
commit, then `git tag vX.Y.Z && git push origin main vX.Y.Z`. If `ci` passed on the commit
before, don't wait for it again: the version is all that changed, and every release
workflow tests its build, or at least runs it, before publishing it.

The tag starts four workflows at once, which take 10 to 25 minutes:
- `package` builds, signs and publishes the Arch package to the `repo` release.
- `macos-app` and `windows-app` attach their files and checksums to the tag's GitHub
  release. They start from what `ci` built on `main`, so push `main` first when the
  dependencies changed. A tag with a suffix, like `v0.10.0-beta.1`, makes a pre-release and
  skips the Linux packages.
- `deb` does the same for Debian and Ubuntu, and updates their apt repositories.

Then run `packaging/release/finish.py`. It points
[homebrew-tap](https://github.com/ManofJELLO/homebrew-tap) and
[scoop-bucket](https://github.com/ManofJELLO/scoop-bucket) at the new version as soon as
each one's zip is up, waits for the workflows, and says if one failed. The templates for
both are in `packaging/homebrew/` and `packaging/scoop/`.

## The name

It was Fishsticks & Custard up to 0.31. What's seen says Custard Fish; what other programs
know it by keeps the old name, because changing that would break what people have:

- the app and bundle ID `dev.fsc.FishsticksAndCustard` (window rules, launchers, macOS
  permissions), the tray's ID, and on Windows the installer's `AppId` and its folder
- the apt repositories' Origin and Label (`apt update` stops when they change)
- files with the old mark in `memory.rs` and `conversations.rs`, which are still read
- `packaging/arch/fishsticks-and-custard.asc`, a copy of the signing key: HyprCustard and the
  README up to 0.31 fetch it from there

And for updates from those versions, a release also has the Windows zip, the pacman database
and an empty `.deb` under the old name, the Scoop bucket has both manifests, the tap a
`cask_renames.json`, and the flake aliases. GitHub sends the old address on to this one for
as long as nobody makes a repository of the old name.

## Screenshots

The README images in `docs/images` come from a separate test instance of `fscd`, so
they never show your own conversations or settings. It runs with its own
`XDG_CONFIG_HOME` (wake word off, `speak = "never"`, plus a copy of your `qt6ct` folder
for the colours) and `XDG_DATA_HOME`, a short `XDG_RUNTIME_DIR`, an empty
`PIPEWIRE_RUNTIME_DIR`, and `QT_QPA_PLATFORM=offscreen QT_QPA_PLATFORMTHEME=qt6ct
FSC_SHOT=popup.png`, so nothing appears on screen. `fsc show` and `fsc ask "…"` fill the
popup; `fsc hide` then `fsc show` fits it to what's in it before the capture. The corners
are rounded in ImageMagick.

`packaging/icons/custard-fish/generate.py` draws the icon, as the SVGs beside it; the tray
icon in `icon.rs` is built from those. After a change to it, rebuild, run
`fscd --dump-icons DIR` (in the test instance), then `packaging/icons/make.sh DIR`, which
makes the app icon, the Windows Setup's pictures and `tray-icons.png`. The macOS picture is a
screenshot taken on a Mac.
