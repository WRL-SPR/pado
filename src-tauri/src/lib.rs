mod agent;
mod checkpoint;
mod extensions;
mod fs;
mod lsp;
mod migrate;
mod pty;
mod skills;
mod taskstore;
mod worktree;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    migrate::data_folder();
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .register_uri_scheme_protocol("padoext", |ctx, request| extensions::serve(ctx.app_handle(), &request))
        .manage(pty::PtyState::default())
        .manage(lsp::LspState::default())
        .manage(agent::AgentState::default())
        .invoke_handler(tauri::generate_handler![
            fs::read_dir,
            fs::stat,
            fs::read_file,
            fs::write_file,
            fs::remove_file,
            fs::path_inside,
            pty::pty_spawn,
            pty::pty_write,
            pty::pty_resize,
            pty::pty_kill,
            lsp::lsp_start,
            lsp::lsp_send,
            lsp::lsp_stop,
            lsp::run_command,
            lsp::servers_dir,
            extensions::extensions_dir,
            extensions::extension_remove,
            extensions::dev_log,
            skills::skill_roots,
            skills::skill_remove,
            agent::agent_start,
            agent::agent_send,
            agent::agent_close_input,
            agent::agent_kill,
            checkpoint::checkpoint_take,
            checkpoint::checkpoint_diff,
            checkpoint::checkpoint_read,
            checkpoint::checkpoint_restore,
            worktree::worktree_supported,
            worktree::worktree_create,
            worktree::worktree_apply,
            worktree::worktree_remove,
            worktree::worktree_leftovers,
            worktree::worktree_unapplied,
            taskstore::tasks_load,
            taskstore::tasks_save,
            taskstore::tasks_delete,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
