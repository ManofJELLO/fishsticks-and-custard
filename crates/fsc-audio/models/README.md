# Models built into the program

## smart-turn-v3.2-cpu.onnx

Pipecat's [Smart Turn](https://github.com/pipecat-ai/smart-turn) v3.2, the int8 build
for the CPU: it hears whether the user has finished what they were saying
(`src/turn.rs`). BSD 2-Clause, Copyright (c) 2024–2025, Daily; the licence is in
[THIRD-PARTY.md](../../../THIRD-PARTY.md).

From <https://huggingface.co/pipecat-ai/smart-turn-v3/resolve/f766f81d3cfdf7737ac64aad813d91bbfd56bf93/smart-turn-v3.2-cpu.onnx>,
8,679,182 bytes, SHA-256
`2bb026316b14a660486a75b1733cd3fbab8c2fd0314dc9af7be49f8cca967e4f`.

To move to a newer one: put it here under its own name, change `MODEL` in
`src/turn.rs`, check `features_match_whisper` and `the_model_hears_as_in_python` still
hold (the second needs its number from Python's ONNX Runtime on the new model), and run
`cargo test -p fsc-audio --release -- --ignored --nocapture turn_ends`.
