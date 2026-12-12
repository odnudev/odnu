# Services

`~/.config/odnu/config.toml`:

```toml
# shell = ["zsh"]            # default program for new terminals
# restore_env = "saved"      # after a reboot, terminals start again with their own
#                            # environment, kept in a private file, API keys and
#                            # tokens included (default "login": the login
#                            # environment, and nothing written to disk)

[[service]]
name = "attention"
argv = ["sh", "/path/to/odnu/examples/attention-service.sh"]
# cwd = "~/code/app"
# restart = "always"         # always (default) | on-failure | never
# env = { SLACK_WEBHOOK = "..." }
```

Services start with the server, get the environment your login shell would
give, restart with backoff, keep running when the server restarts, and are ended
(with their whole session) by `odnu server stop --kill`.
`examples/attention-service.sh` is a complete one: it follows `odnu events --all` and
prints every terminal that starts needing you, on any machine in the config, a start
for anything [Notifications](notifications.md) don't do.
