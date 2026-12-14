# CLI screen fixtures

One folder per built-in adapter, one file per screen: `idle.txt` (waiting for input),
`permission.txt` (asking to run something), `clear.txt` (conversation cleared, claude only),
`session.txt` (prints its session id, capture adapters only) and `output.txt` (mid-turn, no prompt
at the bottom).

These are reproductions of each CLI's screens, written from its known prompt text to match the
seeded patterns. They are not yet recorded from real installs; docs/adapters.md lists what has
been checked against a real CLI. To record one, run the CLI in Tako, attach, and save the
screen text here in place of the reproduction.
