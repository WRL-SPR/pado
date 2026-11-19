//! What Pado does when started with a flag rather than a file: one of its MCP servers, or a
//! check of a folder. `main` opens the window only when none of these matched.
use crate::workspace;
use std::path::PathBuf;

/// Runs the flag Pado was started with, when it is one of these; the servers end the process
/// themselves. True when one ran.
pub fn dispatch() -> bool {
    if std::env::args().nth(1).as_deref() == Some("--mcp-chart") { std::process::exit(pado_index::chart::server_main()); }
    // The memory store as an agent's tool (pado-core, memory).
    if std::env::args().nth(1).as_deref() == Some("--mcp-memory") { std::process::exit(pado_core::memory::server_main()); }
    // The verification gate's relay: between an agent and its browser tool (pado-core, gate).
    if std::env::args().nth(1).as_deref() == Some("--mcp-gate") { std::process::exit(pado_core::gate::relay_main()); }
    if matches!(std::env::args().nth(1).as_deref(),Some("--verify-native"|"--verify-agent")) {
        let with_agent=std::env::args().nth(1).as_deref()==Some("--verify-agent");
        let root=std::env::args_os().nth(2).map(PathBuf::from).expect("검증할 폴더를 지정해 주세요");
        let result=workspace::verify(root,with_agent);
        match result{Ok(value)=>println!("{value}"),Err(error)=>{eprintln!("{error}");std::process::exit(1);}}
        return true;
    }
    false
}
