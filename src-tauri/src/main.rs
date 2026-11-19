// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // The Claude CLI starts this same binary as its MCP server ("eyes" for screen capture).
    if std::env::args().any(|arg| arg == "--mcp") {
        live2companion_lib::run_mcp();
        return;
    }
    live2companion_lib::run()
}
