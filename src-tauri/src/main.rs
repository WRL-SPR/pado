// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // The verification gate's relay in front of an agent's MCP server (gate.rs): no window.
    if std::env::args().nth(1).as_deref() == Some("--mcp-gate") {
        std::process::exit(pado_lib::gate::relay_main());
    }
    pado_lib::run()
}
