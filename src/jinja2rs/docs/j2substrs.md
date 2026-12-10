# j2substrs

## Synopsis

**j2substrs** [*options*] [*template_file*]

## Description

{program}`j2substrs` performs variable substitution and template rendering using
environment variables, explicit `-s/--set` overrides, YAML/JSON data files,
Ansible inventories, Kubernetes manifests, and Docker Compose specifications.

See {manpage}`jinja2-rs(1)` and {doc}`cli` for related tools.

## Options

```{program} j2substrs
```

````{option} -f <file>, --file <file>
Read template from {file}`<file>` instead of stdin.
````

````{option} -o <file>, --output <file>
Write rendered output to {file}`<file>` instead of stdout.
````

````{option} --mode <mode>
Template compatibility mode: `jinja2` (default), `minijinja`, `ansible`,
`kubernetes`, or `docker-compose`.
````

````{option} --preview, -y, --yes
Preview rendered output before writing to {option}`--output`, and optionally
auto-confirm prompts.
````

````{option} --strict, --skip-missing, --default-value <val>
Fail on undefined variables ({option}`--strict`), or substitute empty strings /
`<val>` ({option}`--skip-missing`, default).
````

````{option} -s <KEY=VALUE>, --set <KEY=VALUE>
Override or add a template variable (repeatable).
````

````{option} --data-file <FILE[:STRATEGY]>, --data-var <NAME=FILE>, --data-stdin <NAME>
Load YAML/JSON data files or stdin into `manifest` or named variables.
````

````{option} --allow-layering, --merge-strategy <strategy>, --merge-diff-log
Merge multiple data, inventory, manifest, or compose inputs using
`first-wins`, `last-wins`, or `merge-lists`.
````

````{option} --inventory <FILE[:STRATEGY]>, --inventory-stdin, --inventory-inline <YAML>, --inventory-hostname <host>
Load Ansible inventory inputs in `--mode ansible`.
````

````{option} --manifest <FILE[:STRATEGY]>, --manifest-stdin, --manifest-inline <YAML>, --namespace <ns>, --resource-kind-filter <kind>
Load and filter Kubernetes manifests in `--mode kubernetes`.
````

````{option} --compose <FILE[:STRATEGY]>, --compose-stdin, --compose-inline <YAML>, --service-filter <pattern>
Load and filter Docker Compose files in `--mode docker-compose`.
````

## See Also

{manpage}`jinja2-rs(1)`, {doc}`cli`
