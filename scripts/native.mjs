// The developer entry: build, run or test the native app with the workspace's pinned toolchain.
import { spawn } from "node:child_process";
import { join } from "node:path";
import { homedir } from "node:os";
const [mode = "dev", ...paths] = process.argv.slice(2);
if (!["dev", "build", "test"].includes(mode)) throw new Error("native: dev | build | test [folder]");
const args = process.platform === "win32" ? ["+stable-x86_64-pc-windows-msvc"] : [];
args.push(mode === "dev" ? "run" : mode, "--release", "--manifest-path", "crates/pado-native/Cargo.toml");
if (mode === "dev") args.push("--", ...(paths.length ? paths : [process.cwd()]));
const target = process.env.PADO_NATIVE_TARGET ?? join(process.env.LOCALAPPDATA ?? join(homedir(), ".cache"), "pado-native-target");
const child = spawn("cargo", args, { stdio: "inherit", windowsHide: true, env: { ...process.env, CARGO_TARGET_DIR: target } });
child.on("error", error => { console.error(error.message); process.exitCode = 1; });
child.on("exit", code => { process.exitCode = code ?? 1; });
