# firemage-cli-support

Resource commands use one backend for authenticated API calls and operations on a local data directory. Each resource's backend methods live under `src/backend/`. The direct runner handles preflight, job completion and declared outputs. Input parsing, reference resolution, private file creation and proxy transport are shared by the command crates.
