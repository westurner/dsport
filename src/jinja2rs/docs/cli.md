# Jinja2rs Command-Line Tools

`jinja2rs` provides two CLI binaries:

## `j2rs`

Render a Jinja2 template file (or `-` for stdin) using `-D key=value` context
variables, or forward to Python when configured.

```text
j2rs <TEMPLATE_FILE|-> [-D key=value ...]
```

## `j2substrs`

Substitute variables and render Jinja2 templates from environment variables,
custom `-s/--set` variables, YAML/JSON `--data-file` / `--data-var` inputs,
Ansible inventories (`--mode ansible`), Kubernetes manifests
(`--mode kubernetes`), or Docker Compose files (`--mode docker-compose`).

```text
j2substrs [OPTIONS] [TEMPLATE_FILE]
```

Key options:

- `--mode <jinja2|minijinja|ansible|kubernetes|docker-compose>`
- `-f, --file <PATH>`, `-o, --output <PATH>`, `--preview`, `-y, --yes`
- `--strict` / `--skip-missing`, `--default-value <VALUE>`
- `-s, --set <KEY=VALUE>`, `--data-file <FILE[:STRATEGY]>`, `--data-var <NAME=FILE>`,
  `--data-stdin <NAME>`
- `--allow-layering`, `--merge-strategy <first-wins|last-wins|merge-lists>`, `--merge-diff-log`
- Ansible mode: `--inventory <FILE[:STRATEGY]>`, `--inventory-stdin`, `--inventory-inline <YAML>`,
  `--inventory-hostname <HOST>`
- Kubernetes mode: `--manifest <FILE[:STRATEGY]>`, `--manifest-stdin`, `--manifest-inline <YAML>`,
  `--namespace <NS>`, `--resource-kind-filter <KIND>`
- Docker Compose mode: `--compose <FILE[:STRATEGY]>`, `--compose-stdin`, `--compose-inline <YAML>`,
  `--service-filter <PATTERN>`
