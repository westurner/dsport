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
- `--file <PATH>`, `--output <PATH>`, `--preview`, `--yes`
- `-s, --set <KEY=VALUE>`, `--data-file <PATH>`, `--data-var <KEY=PATH>`,
  `--data-stdin <KEY>`
- Ansible mode: `--inventory <PATH>`, `--inventory-stdin`, `--inventory-inline`,
  `--inventory-hostname <HOST>`
- Kubernetes mode: `--manifest <PATH>`, `--manifest-stdin`, `--manifest-inline`,
  `--namespace <NS>`, `--resource-kind-filter <KIND>`
