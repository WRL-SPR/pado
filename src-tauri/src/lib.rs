mod agent;
mod browser;
mod servo;
mod appstate;
mod checkpoint;
mod extensions;
mod fs;
pub mod gate;
mod lite;
mod login;
mod lsp;
pub mod memory;
mod migrate;
mod pty;
mod registry;
mod flows;
mod scorecard;
mod turncheck;
mod library;
mod skills;
mod space;
mod taskstore;
mod tools;
mod worktree;
mod blame;
mod profiles;
mod host;
mod board;
mod plan;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// `pado --mcp-chart`: the chart (해도) as an MCP server for an agent, no window.
pub fn chart_main() -> i32 {
    pado_index::chart::server_main()
}

pub fn run() {
    migrate::data_folder();
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .register_uri_scheme_protocol("padoext", |ctx, request| extensions::serve(ctx.app_handle(), ctx.webview_label(), &request))
        .register_uri_scheme_protocol("padobrowser", |ctx, request| browser::signal(ctx.app_handle(), ctx.webview_label(), &request))
        .manage(pty::PtyState::default())
        .manage(lsp::LspState::default())
        .manage(agent::AgentState::default())
        .manage(fs::Workspaces::default())
        .manage(space::Spaces::default())
        .manage(browser::Browsers::default())
        .manage(servo::Servos::default())
        .manage(lite::Lites::default())
        .manage(login::Logins::default())
        .manage(gate::Gate::default())
        .setup(|app| {
            // What task browsers fetched for themselves is cleared as the app starts: it comes
            // back when wanted and nothing else is touched (pado-core, storage::clear_rebuildable).
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let _ = pado_core::storage::clear_rebuildable(&host::TauriHost(handle));
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            fs::read_dir,
            fs::stat,
            fs::read_file,
            fs::write_file,
            fs::remove_file,
            fs::path_inside,
            fs::pick_folder,
            fs::workspace_open,
            pty::pty_spawn,
            pty::pty_write,
            pty::pty_resize,
            pty::pty_kill,
            lsp::lsp_start,
            lsp::lsp_send,
            lsp::lsp_stop,
            lsp::lsp_installed,
            lsp::lsp_install,
            lsp::servers_dir,
            extensions::extensions_dir,
            extensions::extension_remove,
            extensions::dev_log,
            skills::skill_roots,
            skills::skill_remove,
            skills::skill_inspect,
            skills::skill_parse,
            skills::skill_find,
            skills::skill_plan,
            skills::skill_picks,
            library::library_list,
            library::library_read,
            library::library_versions,
            library::library_save,
            library::library_rollback,
            library::library_export,
            library::library_delete,
            library::library_pack,
            flows::flow_run,
            flows::flow_draft,
            flows::flow_inputs,
            scorecard::score_table,
            scorecard::score_lines,
            turncheck::turn_risk_signals,
            turncheck::diff_text,
            turncheck::review_findings,
            library::library_reveal_pack,
            agent::agent_start,
            agent::agent_send,
            agent::agent_close_input,
            agent::agent_kill,
            appstate::state_load,
            appstate::state_set,
            registry::registry_get,
            registry::registry_add,
            registry::registry_remove,
            registry::mcp_set_enabled,
            gate::gate_pending,
            gate::gate_answer,
            gate::gate_report,
            gate::gate_policy_get,
            gate::gate_policy_set,
            gate::gate_cross_review,
            gate::gate_steps,
            gate::gate_steps_clear,
            memory::memory_list,
            memory::memory_save,
            memory::memory_delete,
            gate::gate_mcp_probe,
            gate::gate_test_info,
            gate::gate_test_set,
            gate::gate_test_run,
            checkpoint::checkpoint_take,
            checkpoint::checkpoint_diff,
            checkpoint::checkpoint_read,
            checkpoint::checkpoint_restore,
            browser::browser_show,
            servo::servo_info,
            servo::servo_show,
            servo::servo_hide,
            servo::servo_stop,
            browser::browser_hide,
            browser::browser_navigate,
            browser::browser_go,
            browser::browser_tabs,
            browser::browser_new_tab,
            browser::browser_select_tab,
            browser::browser_close_tab,
            browser::browser_reveal,
            lite::lite_start,
            lite::lite_stop,
            login::login_open,
            login::login_lend,
            login::login_take_back,
            login::login_lent,
            space::space_open,
            space::space_close,
            blame::git_blame,
            profiles::profiles_get,
            profiles::profiles_prepare,
            profiles::profiles_role_preamble,
            profiles::profiles_save,
            profiles::profiles_remove,
            board::board_load,
            board::board_save,
            board::board_without_items,
            board::board_flow_set,
            board::board_progress,
            board::board_commits,
            board::board_commit,
            plan::board_packet,
            plan::board_plan,
            plan::board_breaches,
            plan::board_untested,
            plan::board_plan_brief,
            plan::board_plan_parse,
            plan::chart_stats,
            plan::chart_view,
            worktree::worktree_supported,
            worktree::worktree_create,
            worktree::worktree_apply,
            worktree::worktree_remove,
            worktree::worktree_leftovers,
            worktree::worktree_unapplied,
            taskstore::tasks_load,
            taskstore::tasks_save,
            taskstore::tasks_delete,
            tools::env_dirs,
            tools::open_link,
            tools::tool_exists,
            tools::opencode_auth_list,
            tools::git_clone,
            tools::cli_version,
            tools::github_status,
            tools::github_install,
            tools::github_set_token,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
