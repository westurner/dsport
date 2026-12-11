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
`kubernetes` (`k8s`), or `docker-compose` (`docker_compose` / `compose`).
````

````{option} -s <KEY=VALUE>, --set <KEY=VALUE>
Override or add a template variable (repeatable).
````

### Interactive Preview Options

````{option} --preview
Show rendered output and prompt for confirmation before writing to
{option}`--output`.
````

````{option} -y, --yes
Automatically accept {option}`--preview` confirmation without prompting.
````

### Undefined Variable Handling

````{option} --strict
Treat undefined template variables as errors and exit non-zero.
````

````{option} --skip-missing
Replace undefined template variables with empty strings (default behavior).
````

````{option} --default-value <val>
Substitute `<val>` for undefined variables when using {option}`--skip-missing`.
````

### Data Input Options

````{option} --data-file <FILE[:STRATEGY]>
Load a YAML or JSON data file into `manifest` with an optional per-source
merge strategy (repeatable).
````

````{option} --data-var <NAME=FILE>
Load a YAML or JSON file into the named template variable `NAME` (repeatable).
````

````{option} --data-stdin <NAME>
Read YAML or JSON data from stdin into the named template variable `NAME`.
````

### Layering and Merging Options

````{option} --allow-layering
Allow merging multiple inventory, manifest, or compose inputs.
````

````{option} --merge-strategy <strategy>
Select the multi-source merge strategy: `first-wins`, `last-wins` (default), or
`merge-lists`.
````

````{option} --merge-diff-log
Emit a diagnostic diff log showing how layered inputs merged.
````

### Ansible Inventory Options

````{option} --inventory <FILE[:STRATEGY]>
Load an Ansible inventory file in `--mode ansible`.
````

````{option} --inventory-stdin
Read an Ansible inventory from stdin in `--mode ansible`.
````

````{option} --inventory-inline <YAML>
Parse an inline YAML or JSON Ansible inventory string in `--mode ansible`.
````

````{option} --inventory-hostname <host>
Set `inventory_hostname` for template evaluation in `--mode ansible`.
````

### Kubernetes Manifest Options

````{option} --manifest <FILE[:STRATEGY]>
Load a Kubernetes manifest file in `--mode kubernetes`.
````

````{option} --manifest-stdin
Read a Kubernetes manifest from stdin in `--mode kubernetes`.
````

````{option} --manifest-inline <YAML>
Parse an inline YAML Kubernetes manifest in `--mode kubernetes`.
````

````{option} --namespace <ns>
Filter Kubernetes resources to namespace `<ns>` in `--mode kubernetes`.
````

````{option} --resource-kind-filter <kind>
Filter Kubernetes resources by `kind` (for example `Pod` or `Deployment`).
````

### Docker Compose Options

````{option} --compose <FILE[:STRATEGY]>
Load a Docker Compose file in `--mode docker-compose`.
````

````{option} --compose-stdin
Read a Docker Compose specification from stdin in `--mode docker-compose`.
````

````{option} --compose-inline <YAML>
Parse an inline YAML Docker Compose specification in `--mode docker-compose`.
````

````{option} --service-filter <pattern>
Filter Docker Compose services matching `<pattern>` in `--mode docker-compose`.
````

## See Also

{manpage}`jinja2-rs(1)`, {doc}`cli`
