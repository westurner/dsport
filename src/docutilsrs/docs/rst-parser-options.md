### Parser and Input Safety Options

These options apply to reStructuredText (`.rst`), MyST Markdown (`.md`),
TeX/LaTeX (`.tex`, `.latex`), and soon also notebook (`.ipynb`,) inputs.

````{option} --no-file-insertion
Disable file insertion, including included files and input files referenced by
the document.
````

````{option} --file-insertion-enabled
Enable file insertion. This is the default.
````

````{option} --no-raw
Disable raw content in the document.
````

````{option} --raw-enabled
Enable raw content. This is the default.
````

````{option} --root-prefix <dir>
Restrict file insertion to paths under `<dir>`.
````

````{option} --source-root <dir>
Confine file insertion to paths inside `<dir>`, subject to
{option}`--include-outside-srcroot-patterns`.
````

````{option} --include-outside-srcroot-patterns <glob>
Allow file insertion for paths outside {option}`--source-root` matching
`<glob>` (comma-separated or repeatable; patterns are relative to
`source_root`, or absolute).
````
