# firemage-cli-config

The CLI flattens these argument types into its server, direct and client commands. Flags and environment variables become plain `firemage-config` overrides before merging with the saved TOML. Secret-bearing proxy arguments redact rejected values and hide environment values in help.
