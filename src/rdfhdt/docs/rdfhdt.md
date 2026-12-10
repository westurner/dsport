# rdfhdt

## Synopsis

**rdfhdt** `export` [*options*] &lt;*input*&gt; &lt;*output*&gt;

**rdfhdt** `import` [*options*] &lt;*input*&gt; &lt;*output*&gt;

## Description

{program}`rdfhdt` converts between Oxigraph RDF serializations (`jsonld`, `n3`,
`nq`, `nt`, `rdf`, `trig`, `ttl`) and compressed binary RDF-HDT / RDF-HDTQ
artifacts.

See {doc}`cli` for the CLI overview.

## Subcommands & Options

```{program} rdfhdt
```

````{describe} export <input> <output>
Convert an RDF input (`<input>` or `-` for stdin) to HDT or HDTQ (`<output>` or
`-` for stdout).
````

````{describe} import <input> <output>
Convert an HDT or HDTQ artifact back into an RDF serialization.
````

```{rubric} Export Options
```

````{option} --input-format <format>
Input RDF serialization (`jsonld`, `n3`, `nq`, `nt`, `rdf`, `trig`, `ttl`;
default `nt`).
````

````{option} --output-format <format>
Output binary format: `hdt` (default) or `hdtq`.
````

````{option} --base-iri <iri>
Dataset base IRI written into the HDT header (default
`https://example.invalid/rdfhdt-dataset`).
````

````{option} --graph-policy <policy>
Named-graph policy for `hdt`: `reject` (default) or `flatten`.
````

````{option} --annotation-mode <mode>
HDTQ annotation bitmap mode for `--output-format hdtq`: `ag` (default) or
`at`.
````

```{rubric} Import Options
```

````{option} --input-format <format>
Input artifact format: `hdt` (default) or `hdtq`.
````

````{option} --output-format <format>
Output RDF serialization (default `nt`).
````

## See Also

{manpage}`docindex(1)`, {doc}`cli`
