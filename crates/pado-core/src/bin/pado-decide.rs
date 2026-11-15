//! JSON boundary for the local ranker and any Pado shell. No worker is launched here.
use pado_core::decision::{self, Event, Judgments, Plan, Policy, State};
use serde::Deserialize;
use serde_json::json;
use std::io::{Read, Write};

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
enum Input {
    Plan {
        state: State,
        judgments: Judgments,
        policy: Policy,
    },
    Reserve {
        state: State,
        judgments: Judgments,
        policy: Policy,
        plan: Plan,
    },
    Transition {
        state: State,
        task: String,
        run_id: String,
        event: Event,
    },
}

fn main() {
    let result = (|| -> Result<serde_json::Value, String> {
        let mut bytes = vec![];
        std::io::stdin()
            .take(1_048_577)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 1_048_576 {
            return Err("input_too_large".into());
        }
        match serde_json::from_slice::<Input>(&bytes).map_err(|e| e.to_string())? {
            Input::Plan {
                state,
                judgments,
                policy,
            } => serde_json::to_value(decision::plan(&state, &judgments, &policy)?),
            Input::Reserve {
                state,
                judgments,
                policy,
                plan,
            } => serde_json::to_value(decision::reserve(&state, &judgments, &policy, &plan)?),
            Input::Transition {
                state,
                task,
                run_id,
                event,
            } => serde_json::to_value(decision::transition(&state, &task, &run_id, event)?),
        }
        .map_err(|e| e.to_string())
    })();
    let (output, code) = match result {
        Ok(value) => (json!({"ok": true, "result": value}), 0),
        Err(error) => (json!({"ok": false, "error": error}), 1),
    };
    let _ = writeln!(std::io::stdout(), "{output}");
    std::process::exit(code);
}
