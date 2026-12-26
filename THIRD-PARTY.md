# What Custard Fish is built on

Custard Fish is under the GNU Affero General Public License, version 3 only
(see [LICENSE](LICENSE)). It's built on the work below, each under its own licence.

## In the program

| Part | What it does | Licence |
|---|---|---|
| [eSpeak NG](https://github.com/espeak-ng/espeak-ng) and pcaudiolib | Turns text into speech sounds for the voices (built in on Windows and macOS, the system's on Linux) | GPL-3.0-or-later |
| [Sonic](https://github.com/waywardgeek/sonic) | Speeds speech up | Apache-2.0 |
| [whisper.cpp](https://github.com/ggml-org/whisper.cpp) (through whisper-rs) | Speech recognition | MIT |
| [ONNX Runtime](https://github.com/microsoft/onnxruntime) (through ort) | Runs the voices, the voice detector and the voice print | MIT |
| [Smart Turn](https://github.com/pipecat-ai/smart-turn) v3.2 (the model, built in) | Hears when you've finished what you were saying | BSD-2-Clause, [below](#smart-turn) |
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
| [Supertonic 3](https://huggingface.co/supertone-oss-archive/supertonic-3), if you pick one of its voices | Speech | [OpenRAIL-M](https://huggingface.co/supertone-oss-archive/supertonic-3/blob/main/LICENSE): any use, business included, except those its Attachment A lists (such as impersonating someone without their consent, or giving medical advice) |
| [Moonshine](https://github.com/moonshine-ai/moonshine) streaming models (tiny, from Moonshine AI's download site), if you turn on live text | Live text | MIT |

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

## Smart Turn

The end-of-turn model built into the program is under this licence:

```
BSD 2-Clause License

Copyright (c) 2024–2025, Daily

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```
