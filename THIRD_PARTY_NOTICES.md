# Third-Party Notices

Floaty itself is licensed under the MIT License ([LICENSE](LICENSE)). The repository also distributes or depends on third-party components subject to their own terms:

## Vendored Live2D Runtimes (`public/`)

The files below live in `public/` and are **proprietary software owned by Live2D Inc.**, governed by the Live2D Proprietary Software License Agreement and **not** covered by the MIT License:

- `public/live2dcubismcore.min.js` — Live2D Cubism Core (Cubism 3/4/5)
- `public/live2d.min.js` — Live2D Cubism 2.1 SDK Web runtime

Redistribution or modification of these files must comply with Live2D Inc.'s license terms (https://www.live2d.com/eula/live2d-proprietary-software-license-agreement_en.html).

## Major Open-Source Dependencies

- `pixi.js` and `@pixi/unsafe-eval` (`^6.5.10`) — MIT License
- `pixi-live2d-display` (`^0.4.0`) — MIT License
- Tauri (`tauri`, `tauri-build`, `tauri-plugin-*`, `@tauri-apps/*`) — Apache-2.0 / MIT
- Windows for Rust (`windows`, `windows-core`) — MIT / Apache-2.0
- `serde`, `serde_json`, `tokio`, `reqwest`, `rustls`, `sha2`, `zip`, `png` — MIT / Apache-2.0 (see `src-tauri/Cargo.lock` for exact versions and transitive licenses)
