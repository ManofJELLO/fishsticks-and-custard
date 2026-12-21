# What Fishsticks & Custard is built on

Fishsticks & Custard is under the GNU Affero General Public License, version 3 only
(see [LICENSE](LICENSE)). It's built on the work below, each under its own licence.

## In the program

| Part | What it does | Licence |
|---|---|---|
| [eSpeak NG](https://github.com/espeak-ng/espeak-ng) and pcaudiolib | Turns text into speech sounds for the voices (built in on Windows and macOS, the system's on Linux) | GPL-3.0-or-later |
| [Sonic](https://github.com/waywardgeek/sonic) | Speeds speech up | Apache-2.0 |
| [whisper.cpp](https://github.com/ggml-org/whisper.cpp) (through whisper-rs) | Speech recognition | MIT |
| [ONNX Runtime](https://github.com/microsoft/onnxruntime) (through ort) | Runs the voices, the voice detector and the voice print | MIT |
| [Qt 6](https://www.qt.io) and [CXX-Qt](https://github.com/KDAB/cxx-qt) | The popup, tray and marker | Qt: LGPL-3.0 (its own libraries, which you can replace); CXX-Qt: MIT or Apache-2.0 |
| [Layer Shell Qt](https://invent.kde.org/plasma/layer-shell-qt) | The layer popup on Linux | LGPL |
| [PipeWire](https://pipewire.org), ALSA | Sound on Linux | MIT; LGPL-2.1-or-later |
| Vulkan loader | Speech recognition on the GPU (shipped on Windows) | Apache-2.0 |
| Microsoft C++ runtime | Shipped on Windows | Microsoft Visual C++ Redistributable terms |
| The Rust libraries in [Cargo.lock](Cargo.lock) | | MIT, Apache-2.0, BSD, ISC, Zlib or Unicode; MPL-2.0 (audio_thread_priority, option-ext); CDLA-Permissive-2.0 (webpki-roots) |
| [0xProto](https://github.com/0xType/0xProto) with [Nerd Fonts](https://www.nerdfonts.com) icons | The popup's font | [SIL Open Font License 1.1](crates/fsc-app/fonts/OFL.txt) |

## Downloaded when you first use them

These aren't part of the program: `fsc fetch-models` and the Voice menu download them
from their makers' pages.

| Model | What it does | Licence |
|---|---|---|
| [Whisper](https://github.com/openai/whisper) (ggml files from [whisper.cpp](https://huggingface.co/ggerganov/whisper.cpp)) | Speech recognition | MIT |
| [Silero VAD](https://github.com/snakers4/silero-vad) | Hears when someone is talking | MIT |
| CAM++ ([3D-Speaker](https://github.com/modelscope/3D-Speaker), as packaged by [sherpa-onnx](https://huggingface.co/csukuangfj/speaker-embedding-models)) | Recognises your voice | Apache-2.0 |
| [Piper voices](https://huggingface.co/rhasspy/piper-voices) | Speech | Per voice, below |

### The voices

Each voice's licence is in its `MODEL_CARD` on
[huggingface.co/rhasspy/piper-voices](https://huggingface.co/rhasspy/piper-voices). For
the voices FSC offers, as of December 2026:

- **Free for any use** (CC0, public domain, Apache-2.0 or Unlicense): most of them,
  including Thorsten and Kerstin (German), Paola (Italian), Faber (Portuguese, Brazil),
  Davefx (Spanish), Pim (Dutch), Dmitri (Russian), Tetiana (Ukrainian) and Bryce, Joe,
  John, Kristin, LJSpeech, Mike, Norman, Reza Ibrahim and Sam (US English).
- **Free with credit** (CC-BY 4.0): Alba, Cori and HiFi TTS 92 (English), Kasandra
  (Czech), Siwis (French), Serena (Italian), Alma (Swedish), Vais1000 (Vietnamese). Also
  share-alike (CC-BY-SA 4.0): Northern English Male, Daniela (Spanish, Argentina).
- **Non-commercial use only** (CC BY-NC-SA 4.0): Ryan and HFC female and male (US
  English), Pratham and Priyamvada (Hindi), KSS (Korean), DFKI (Turkish), Ruslan
  (Russian).
- **Research use only**: Lessac (US English), under the
  [Blizzard 2013 research licence](https://www.cstr.ed.ac.uk/projects/blizzard/2013/lessac_blizzard2013/license.html).
  Several others, some of those above among them, were trained on top of it; their
  cards say which.
- **AGPL-3.0**: Tom (French).
- **Other or unstated terms**, see their cards: Alan (the English default), Amy, Jenny
  Dioco and Kusal (English), Rohan (Hindi, IIT Madras licence), News TTS (Indonesian),
  Huayan (Chinese), Irina (Russian), Lisa (Swedish).

For use at home, all of them are fine. If you use FSC in a business, pick a voice from
the first two groups.
