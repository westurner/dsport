# Sphinx (`sphinxdoc`) vs. `sphinxdocrs` LSP API & Test Comparison Report

Generated via `sphinxdocrs` LSP `textDocument/documentSymbol` analysis (`sphinx-source-status --compare-tests`).

## 1. Aggregate Tree Summary

| Tree | Files | Total Symbols | API Callables (`fn`/`def`) | API Types (`class`/`struct`/`enum`/`trait`) | Test Functions |
| --- | ---: | ---: | ---: | ---: | ---: |
| `sphinx` API (`src/sphinx/sphinx`) | 245 | 6893 | 4890 | 768 | 3 |
| `sphinx` tests (`src/sphinx/tests`) | 143 | 2138 | 0 | 0 | 1562 |
| `sphinxdocrs` crate (`src/sphinxdocrs/src`, incl. inline `#[cfg(test)]`) | 122 | 4718 | 2202 | 666 | 1392 |
| `sphinxdocrs` Rust integration tests (`src/sphinxdocrs/tests`) | 54 | 1178 | 0 | 0 | 955 |
| `sphinxdocrs` Python bridge tests (`src/tests/test_sphinx*`) | 10 | 94 | 0 | 0 | 86 |
| **`sphinxdocrs` combined** | **186** | **5990** | **2202** | **666** | **2433** |

## 2. Per-Subsystem API & Test Function Breakdown

| Subsystem | `sphinx` API (`fn`/`cls`) | `sphinxdocrs` API (`fn`/`type`) | `sphinx` Test Files | `sphinx` Test Fns | `sphinxdocrs` Test Sources | `sphinxdocrs` Test Fns |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `errors` | 7 / 13 | 40 / 22 | 1 | 2 | 4 | 14 |
| `events` | 37 / 2 | 19 / 11 | 1 | 3 | 4 | 31 |
| `project` | 5 / 1 | 10 / 4 | 1 | 7 | 3 | 14 |
| `addnodes` | 17 / 51 | 10 / 46 | 1 | 1 | 2 | 45 |
| `config` | 48 / 4 | 100 / 13 | 2 | 53 | 2 | 69 |
| `extension & registry` | 43 / 2 | 173 / 61 | 13 | 82 | 12 | 164 |
| `versioning` | 6 / 1 | 9 / 1 | 1 | 10 | 2 | 52 |
| `util` | 502 / 89 | 137 / 24 | 21 | 191 | 16 | 267 |
| `locale & intl` | 26 / 1 | 57 / 14 | 3 | 68 | 4 | 83 |
| `quickstart (C1)` | 20 / 2 | 34 / 14 | 1 | 10 | 6 | 52 |
| `build & cli (C2)` | 51 / 2 | 104 / 36 | 2 | 12 | 10 | 146 |
| `apidoc (C3)` | 24 / 2 | 47 / 16 | 1 | 28 | 3 | 40 |
| `autosummary / autogen (C4)` | 50 / 10 | 21 / 7 | 2 | 30 | 4 | 56 |
| `application` | 85 / 2 | 33 / 10 | 1 | 8 | 2 | 51 |
| `environment & toctree` | 132 / 12 | 257 / 11 | 4 | 28 | 7 | 278 |
| `builders & writers` | 1323 / 82 | 273 / 72 | 29 | 309 | 31 | 441 |
| `roles & directives` | 81 / 44 | 7 / 5 | 13 | 98 | 2 | 46 |
| `domains & source_docs (LSP/H14)` | 1431 / 255 | 475 / 139 | 10 | 209 | 21 | 240 |
| `theming` | 26 / 3 | 84 / 33 | 3 | 16 | 3 | 74 |
| `search & stemming` | 80 / 26 | 54 / 12 | 1 | 15 | 4 | 35 |
| `autodoc & pycode` | 420 / 59 | 102 / 37 | 19 | 262 | 4 | 50 |
| `intersphinx` | 44 / 6 | 18 / 6 | 3 | 34 | 2 | 36 |
| `highlighting & transforms & other ext` | 364 / 82 | 11 / 0 | 11 | 91 | 1 | 1 |
