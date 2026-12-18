# ADR 0003 — Run built-in models in a private llama.cpp server

**Status** Accepted and implemented as the `blitz.llama-cpp` runtime plugin and the
`blitz.nanbeige` model plugin. See [the architecture notes](../architecture.md#built-in-models).

## Context

Ask AI should work without a server of the user's own or an account. A small reasoning model,
Nanbeige4.3 3B, answers command questions well enough on an ordinary computer. It needs a runtime
that is light to ship, runs on Windows, macOS and Linux, uses a GPU where there is one, applies
the model's own chat template and keeps its reasoning out of the answer. The model and runtime
arrive as plugins, through the same pinned downloads as managed shells.

## Alternatives

- **llama.cpp linked into Blitz** through Rust bindings. One process and no port, but every
  build compiles a large C++ project with CMake, GPU backends are chosen at compile time, and a
  crash in inference or a GPU driver takes the terminal down with it.
- **A pure Rust engine** such as candle or mistral.rs. No C++ toolchain, but GPU support is
  also a compile-time choice (CUDA or Metal, no Vulkan), model coverage trails llama.cpp, and
  Blitz would grow by a large dependency tree that most users never use.
- **Ollama or LM Studio installed for the user.** Both are full applications with their own
  services, updates and model stores, more than one model needs.
- **The `llama-server` program from llama.cpp's releases**, downloaded on first use.

## Decision

Run upstream `llama-server` as a child process. Its releases are pinned per platform in a plugin
like any portable runtime: Vulkan builds on Windows x64 and Linux, which use any GPU with a
driver and fall back to the CPU, Metal on Apple silicon and the CPU build on Windows on Arm.
Intel Macs have no upstream build and get no built-in model.

- The server listens on 127.0.0.1 at a free port and requires a random key that Blitz passes
  through the environment. Its web page, slot inspection and downloads are turned off, and a
  model plugin cannot set the address, port, key, file or anything that reaches the network.
- It runs below normal priority on Windows and in a job object that ends it with Blitz, even
  after a crash. Elsewhere Blitz stops it when it quits.
- The model file streams to disk in bounded, resumable pieces and is verified against its pin.
- A model plugin tunes the server for short answers. Nanbeige4.3 3B gets an 8k context, a full
  precision cache and at most 256 tokens of reasoning.

## Measurements

Nanbeige4.3 3B at Q6_K on an RTX 2060 SUPER with 8 GB, shared with the desktop. The file holds
4.2B parameters, so it is larger than its name says. `llama-bench` reads prompts at 1,361
tokens/s and writes 47 tokens/s with every layer on the GPU and flash attention, so the
runtime is not the limit. The time to an answer is the length of the reasoning.

| Server settings                             | Answer    | Writing    |
| ------------------------------------------- | --------- | ---------- |
| 32k context, q8_0/q5_1 cache                | 29–44 s   | ~39 tok/s  |
| 8k context, f16 cache                       | 15–33 s   | ~45 tok/s  |
| … with `--reasoning-effort low`             | no change |            |
| … with `--reasoning-budget 256` (shipped)   | 7–8 s     | ~45 tok/s  |
| CUDA build of the same release, 8k context  | 23–60 s   | ~41 tok/s  |

The 32k context with an f16 cache does not fit in 8 GB. CUDA brings nothing here, which keeps
the single Vulkan build per platform. Answers with the budget stayed correct on the command
questions tried; a harder question can be cut short in its reasoning, and a plugin can raise the
budget.

## Consequences

Blitz itself grows by a few hundred lines and no new heavy dependency. The first use downloads
about 30 MB of runtime and the model, 3.7 GB for Nanbeige4.3 3B at Q6_K. A failing runtime ends
in an error message instead of a crashed terminal. On macOS and Linux a crashed Blitz can leave
the server running until the user ends it. Updating llama.cpp means new pins in one manifest;
the `pin --runtime-archive` example prints them.
