## Codebase Memory MCP — Rust design/algorithm adaptations

Source: https://github.com/DeusData/codebase-memory-mcp

Pado's `crates/pado-index/src/{service,chart,calls}.rs` adapt the shared project registry/lifecycle,
adaptive repair interval, and staged call-resolution design into Rust. No upstream binary, UI,
SQLite store or embedded type resolver is bundled by this adaptation.

Reviewed upstream files (Git blob SHA):
- `src/daemon/daemon.c`: `f6f4315b77419ac071935eff8ede6bc0b1029010`
- `src/store/graph_mem.c`: `e046e3801dda9e4af15801d5f0b2cb018d3af05c`
- `src/watcher/watcher.c`: `3bdd1a6c32c4f8277e08a373bb57857d02579922`
- `src/watcher/watcher.h`: `571b2012394ae787c060104bcbf5934a4c351e7f`
- `src/pipeline/pass_calls.c`: `2cdcda85ab93b91fe4e4008a2f3fb549ddcfea00`

MIT License

Copyright (c) 2025 DeusData

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

Additional Rust dependencies for this change: `notify` 8.2.2 (CC0-1.0),
`notify-types` 2.3.0 (MIT OR Apache-2.0), `getrandom` 0.4.3 (MIT OR Apache-2.0).
