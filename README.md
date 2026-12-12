# LinTimer

A simple, direct speedrun timer for Linux that uses evdev for global input handling.

## Features

- Global Hotkeys: Works everywhere (fullscreen games, different DEs) by reading
  input directly from `/dev/input/`.

- Low Latency: Uses evdev event polling for fast, reliable input processing.

- Livesplit Backend: Built on livesplit-core for industry-standard timing accuracy.

- Responsive UI: Built with eframe and egui.

## Technologies

- Language: Rust

- Input Handling: evdev, nix (for poll)

- Timer Engine: livesplit-core

- UI: eframe / egui

- Concurrency: parking_lot (for safe shared state)

- Serialization: serde, serde_json

## Setup

- Add user to input group (required for `/dev/input/` access):

```bash
sudo usermod -aG input $USER
```

> Note: Log out and back in for changes to take effect.

Build the project:

```bash
cargo build --release
```

## Running

Run the resulting binary from the target/release directory. Bind your keys in the
UI by clicking an action and pressing your desired key.

## License

Copyright (C) 2026 Bence
Licensed under the GPL-3.0. See LICENSE for details.

Not associated with the official LiveSplit team.
