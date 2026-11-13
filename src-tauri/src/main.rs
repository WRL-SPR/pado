// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // The verification gate's relay in front of an agent's MCP server (gate.rs): no window.
    if std::env::args().nth(1).as_deref() == Some("--mcp-gate") {
        std::process::exit(pado_lib::gate::relay_main());
    }
    // The memory store as an MCP server for an agent (memory.rs): no window.
    if std::env::args().nth(1).as_deref() == Some("--mcp-memory") {
        std::process::exit(pado_lib::memory::server_main());
    }
    // The chart (해도) as an MCP server for an agent (pado-index's chart.rs): no window.
    if std::env::args().nth(1).as_deref() == Some("--mcp-chart") {
        std::process::exit(pado_lib::chart_main());
    }
    pado_lib::run()
}
