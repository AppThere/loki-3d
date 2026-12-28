//! Headless automation: a JSON-lines control channel, an MCP server and a CLI over the same engine commands the app
//! runs, like TextureCraft's.
//!
//! Not written yet (phase 1 of the plan). The MCP server will refuse to start without read and write roots and will
//! keep file access inside them.
