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
    // The team board as a lead's or a worker's tool; who it is comes in its environment (pado-core, team_mcp).
    if std::env::args().nth(1).as_deref() == Some("--mcp-team") { std::process::exit(pado_core::team_mcp::server_main()); }
    // The terminals that outlive the window, when the user turned that on (pado-core, pty_daemon).
    if std::env::args().nth(1).as_deref() == Some("--pty-daemon") {
        let Some(data) = data_dir() else { std::process::exit(2) };
        std::process::exit(pado_core::pty_daemon::server_main(&data));
    }
    // The installer, before it removes or replaces this program: that daemon ends, its shells too.
    if std::env::args().nth(1).as_deref() == Some("--pty-daemon-stop") {
        let Some(data) = data_dir() else { std::process::exit(0) };
        std::process::exit(pado_core::pty_daemon::stop_main(&data));
    }
    if matches!(std::env::args().nth(1).as_deref(),Some("--verify-native"|"--verify-agent")) {
        let with_agent=std::env::args().nth(1).as_deref()==Some("--verify-agent");
        let root=std::env::args_os().nth(2).map(PathBuf::from).expect("검증할 폴더를 지정해 주세요");
        // What the check starts ends with it, however it was left: its caller waits for all of it.
        if let Err(error)=pado_core::proc::end_with_this_process(){eprintln!("{error}");}
        let result=workspace::verify(root,with_agent);
        match result{Ok(value)=>println!("{value}"),Err(error)=>{eprintln!("{error}");std::process::exit(1);}}
        return true;
    }
    false
}

/// Pado's data folder, as the window's workspace finds it.
#[cfg(not(test))]
pub fn data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("dev.pado.app"))
}

/// Tests keep to a data folder of their own: the user's settings (offline mode, the agent last
/// chosen, the theme) never steer a test, and no test writes among the user's data.
#[cfg(test)]
pub fn data_dir() -> Option<PathBuf> {
    Some(std::env::temp_dir().join(format!("pado-native-test-data-{}", std::process::id())))
}
