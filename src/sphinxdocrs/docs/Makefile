# Minimal makefile for Sphinx documentation
#

# You can set these variables from the command line, and also
# from the environment for the first two.
SPHINXOPTS    ?=
SPHINXDOCRS_BIBTEX ?= 0
SPHINXENV     ?= SPHINXDOCRS_NATIVE=1 SPHINXDOCRS_BIBTEX=$(SPHINXDOCRS_BIBTEX) 
# SPHINXDOCRS_FEATURES= --features csl-citeproc
SPHINXBUILD   ?= cargo run --verbose --manifest-path ../../../Cargo.toml -p sphinxdocrs --bin sphinx-build-rs --
SOURCEDIR     = .
BUILDDIR      = _build

# Put it first so that "make" without argument is like "make help".
help:
	@$(SPHINXENV) $(SPHINXBUILD) -M help "$(SOURCEDIR)" "$(BUILDDIR)" $(SPHINXOPTS) $(O)

.PHONY: help Makefile

# Catch-all target: route all unknown targets to Sphinx using the new
# "make mode" option.  $(O) is meant as a shortcut for $(SPHINXOPTS).
%: Makefile
	# Building sphinxdocrs docs with
	$(SPHINXENV) $(SPHINXBUILD) -M $@ "$(SOURCEDIR)" "$(BUILDDIR)" $(SPHINXOPTS) $(O)
