# `rdfhdt` CLI

`rdfhdt` converts between RDF serializations and compressed RDF-HDT / RDF-HDTQ
artifacts.

```text
rdfhdt <export|import> [OPTIONS] <INPUT> <OUTPUT>
```

## Subcommands

### `export`

Convert an RDF input (`jsonld`, `n3`, `nq`, `nt`, `rdf`, `trig`, `ttl`, or `-`
for stdin) into HDT or HDTQ:

- `--input-format <FORMAT>` (default `nt`)
- `--output-format <hdt|hdtq>` (default `hdt`)
- `--base-iri <IRI>` (default `https://example.invalid/rdfhdt-dataset`)
- `--graph-policy <reject|flatten>` (for `hdt`, default `reject`)
- `--annotation-mode <ag|at>` (for `hdtq`, default `ag`)

### `import`

Convert an HDT or HDTQ file back to an RDF serialization (`-` for stdout):

- `--input-format <hdt|hdtq>` (default `hdt`)
- `--output-format <FORMAT>` (default `nt`)
